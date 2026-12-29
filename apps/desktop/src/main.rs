#[cfg(windows)]
mod windows_shell;

#[cfg(target_os = "linux")]
mod omarchy_theme;

#[cfg(any(target_os = "linux", windows))]
mod desktop {
    #[cfg(windows)]
    use crate::windows_shell::register_editor_shortcuts;
    #[cfg(target_os = "linux")]
    use gtk::{gdk, glib::Propagation, prelude::*};
    use offish::agent::codex::auth::AccountStore;
    use offish::agent::cursor::auth::AccountStore as CursorAccountStore;
    use offish::agent::document_review::transport as review;
    use offish::agent::{
        Conversation, CreationReceipt, FixtureAccess, FixtureScope, Prepared, Request, Update,
    };
    use offish::docx::{self, ImportControl};
    use offish::export;
    #[cfg(target_os = "linux")]
    use offish::export_destination::Destination;
    use offish::export_templates::{self, Library};
    use offish::markdown::SourceEdits;
    use offish::markdown::table_cell::{self, TableCell, TableCellAddress};
    use offish::pdf;
    use offish::workspace::context::history::{
        ChatAction, ChatList, ChatSettings, HistoryStore, Message, Provider,
    };
    use offish::workspace::git::{GitCommitOutcome, GitFileDetails};
    use offish::workspace::review::{Acceptance, Proposal, ReviewHistory};
    use offish::workspace::search::{NameHit, SearchIndex, SearchReport, SearchRoot};
    use offish::workspace::{Document, Entry, PreviewImage, Save, TrashEntry, Workspace};
    use offish::workspaces::{
        ActiveWorkspace, CatalogStore, MarkdownPreview, SavedWorkspace, canonical_roots,
    };
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::{
        collections::{HashMap, HashSet},
        io,
        path::PathBuf,
        sync::{Arc, Mutex},
    };
    use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};

    type Current = Mutex<Runtime>;
    type Response<T> = Result<T, String>;

    #[cfg(target_os = "linux")]
    #[tauri::command]
    async fn desktop_theme() -> Option<crate::omarchy_theme::Appearance> {
        crate::omarchy_theme::active()
    }

    #[cfg(not(target_os = "linux"))]
    #[tauri::command]
    async fn desktop_theme() -> Option<()> {
        None
    }

    struct Runtime {
        catalog: CatalogStore,
        recovery: PathBuf,
        chat: PathBuf,
        conversations: HashMap<u32, Conversation>,
        chat_scope: u64,
        creation_receipt: Option<CreationReceipt>,
        accounts: AccountStore,
        cursor_accounts: CursorAccountStore,
        active: Option<ActiveWorkspace>,
        warning: Option<String>,
        search: Arc<Mutex<SearchIndex>>,
        private_paths: Vec<PathBuf>,
        templates: Library,
        import_job: Option<ActiveImport>,
        docx_selection: Option<HostSelection>,
        next_docx_selection: u64,
        pdf_selection: Option<HostSelection>,
        next_pdf_selection: u64,
        #[cfg(target_os = "linux")]
        export_selection: Option<ExportSelection>,
        #[cfg(target_os = "linux")]
        export_job: Option<(u64, ImportControl)>,
        #[cfg(target_os = "linux")]
        next_export_selection: u64,
        closing: HashSet<(u64, u32)>,
        rolling_back: Option<u64>,
        folder_change: Option<FolderChange>,
    }

    enum ActiveImport {
        Docx(ImportControl),
        Pdf(ImportControl),
    }

    impl ActiveImport {
        fn control(&self) -> &ImportControl {
            match self {
                Self::Docx(control) | Self::Pdf(control) => control,
            }
        }
    }

    struct HostSelection {
        key: String,
        root: Workspace,
        relative: String,
    }

    #[cfg(target_os = "linux")]
    struct ExportSelection {
        id: u64,
        scope: u64,
        source: String,
        base: String,
        format: export::Format,
        template: String,
        destination: Destination,
    }

    struct FolderChange {
        roots: Vec<PathBuf>,
        action: FolderAction,
        scope: u64,
    }

    enum FolderAction {
        Open,
        Add,
        OpenFile(PathBuf),
    }

    #[derive(serde::Serialize)]
    #[serde(tag = "type", rename_all = "snake_case")]
    enum FolderResult {
        Notice { paths: Vec<PathBuf> },
        Workspace { name: String },
        File(PickedFile),
    }

    impl Runtime {
        fn new(config: PathBuf, data: PathBuf) -> Self {
            Self {
                catalog: CatalogStore::new(config.clone()),
                recovery: data.join("recovery"),
                chat: data.join("chat"),
                conversations: HashMap::new(),
                chat_scope: 1,
                creation_receipt: None,
                accounts: AccountStore::new(data.join("siwc")),
                cursor_accounts: CursorAccountStore::new(data.join("cursor")),
                active: None,
                warning: None,
                search: Arc::default(),
                templates: Library::new(data.join("export-templates")),
                private_paths: vec![config, data],
                import_job: None,
                docx_selection: None,
                next_docx_selection: 0,
                pdf_selection: None,
                next_pdf_selection: 0,
                #[cfg(target_os = "linux")]
                export_selection: None,
                #[cfg(target_os = "linux")]
                export_job: None,
                #[cfg(target_os = "linux")]
                next_export_selection: 0,
                closing: HashSet::new(),
                rolling_back: None,
                folder_change: None,
            }
        }

        fn activate(&mut self, record: SavedWorkspace) -> String {
            let name = record.name();
            self.replace_workspace(Some(ActiveWorkspace::open(record, &self.recovery)));
            self.warning = None;
            name
        }

        fn replace_workspace(&mut self, workspace: Option<ActiveWorkspace>) {
            if let Some(import) = &self.import_job {
                let _ = import.control().cancel();
            }
            #[cfg(target_os = "linux")]
            self.revoke_export();
            for (_, mut conversation) in self.conversations.drain() {
                conversation.revoke();
            }
            self.chat_scope += 1;
            self.creation_receipt = None;
            self.docx_selection = None;
            self.pdf_selection = None;
            self.active = workspace;
            self.search = Arc::default();
            self.folder_change = None;
        }

        #[cfg(target_os = "linux")]
        fn revoke_export(&mut self) {
            self.export_selection = None;
            if let Some((_, control)) = &self.export_job {
                let _ = control.cancel();
            }
        }

        #[cfg(test)]
        fn remember(&mut self, paths: Vec<PathBuf>) -> io::Result<SavedWorkspace> {
            let roots = canonical_roots(paths)?;
            self.catalog.update(|catalog| catalog.remember(roots))
        }

        fn request_folders(
            &mut self,
            paths: Vec<PathBuf>,
            action: FolderAction,
        ) -> io::Result<FolderResult> {
            let roots = canonical_roots(paths)?;
            let catalog = self.catalog.load()?;
            let new_roots: Vec<_> = match (&action, &self.active) {
                (FolderAction::Add, Some(active)) => roots
                    .iter()
                    .filter(|root| !active.record.roots.contains(root))
                    .cloned()
                    .collect(),
                _ if catalog.saved.iter().any(|entry| entry.roots == roots) => Vec::new(),
                _ => roots.clone(),
            };
            let change = FolderChange {
                roots,
                action,
                scope: self.chat_scope,
            };
            if new_roots.is_empty() || catalog.suppress_workspace_ai_notice {
                self.apply_folders(change, false)
            } else {
                self.folder_change = Some(change);
                Ok(FolderResult::Notice { paths: new_roots })
            }
        }

        fn apply_folders(
            &mut self,
            change: FolderChange,
            suppress: bool,
        ) -> io::Result<FolderResult> {
            if self.chat_scope != change.scope {
                return Err(io::Error::other(
                    "The workspace changed. Choose the folders again.",
                ));
            }
            let roots = canonical_roots(change.roots.clone())?;
            if roots != change.roots {
                return Err(io::Error::other(
                    "A selected folder changed. Choose the folders again.",
                ));
            }
            if let FolderAction::OpenFile(path) = &change.action {
                let (workspace, path) = self.catalog.update(|catalog| {
                    if suppress {
                        catalog.suppress_workspace_ai_notice = true;
                    }
                    let record = catalog.remember(roots)?;
                    let workspace = ActiveWorkspace::open(record, &self.recovery);
                    let relative = workspace.selected_file(path)?.ok_or_else(|| {
                        io::Error::other("The selected file is outside its workspace.")
                    })?;
                    Ok((workspace, relative))
                })?;
                let name = workspace.record.name();
                self.replace_workspace(Some(workspace));
                self.warning = None;
                return Ok(FolderResult::File(PickedFile {
                    workspace: name,
                    path,
                    switched: true,
                }));
            }
            let active = self.active.as_ref();
            let record = self.catalog.update(|catalog| {
                if suppress {
                    catalog.suppress_workspace_ai_notice = true;
                }
                if let (FolderAction::Add, Some(active)) = (&change.action, active) {
                    catalog.add_roots(&active.record, roots)
                } else {
                    catalog.remember(roots)
                }
            })?;
            let name = record.name();
            if let (FolderAction::Add, Some(active)) = (change.action, &mut self.active) {
                active.extend(record, &self.recovery);
                Ok(FolderResult::Workspace { name })
            } else {
                Ok(FolderResult::Workspace {
                    name: self.activate(record),
                })
            }
        }

        fn confirm_folders(
            &mut self,
            accepted: bool,
            suppress: bool,
        ) -> io::Result<Option<FolderResult>> {
            let change = self.folder_change.take();
            if !accepted {
                return Ok(None);
            }
            self.apply_folders(
                change.ok_or_else(|| io::Error::other("This folder request expired."))?,
                suppress,
            )
            .map(Some)
        }
    }

    fn chat_workspace(current: &Runtime, scope: u64) -> Response<&ActiveWorkspace> {
        if current.chat_scope != scope {
            return Err("The conversation workspace changed.".into());
        }
        current
            .active
            .as_ref()
            .ok_or_else(|| "Open a workspace folder first.".into())
    }

    fn with_conversation<T>(
        state: &Current,
        scope: u64,
        chat_id: u32,
        call: impl FnOnce(
            &mut Conversation,
            &ActiveWorkspace,
            &[PathBuf],
            &HistoryStore,
        ) -> io::Result<T>,
    ) -> Response<T> {
        let mut current = state
            .lock()
            .map_err(|_| "Conversation state is unavailable.")?;
        chat_workspace(&current, scope)?;
        if current.rolling_back == Some(scope) {
            return Err("Provider sessions are being rolled back.".into());
        }
        ensure_chat_available(&current, scope, chat_id)?;
        let Runtime {
            active,
            chat,
            private_paths,
            conversations,
            ..
        } = &mut *current;
        let workspace = active.as_ref().ok_or("Open a workspace folder first.")?;
        let history = HistoryStore::new(chat, workspace)
            .map_err(|error| error.to_string())?
            .for_chat(chat_id);
        let conversation = match conversations.entry(chat_id) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                history.load().map_err(|error| error.to_string())?;
                entry.insert(Conversation::default())
            }
        };
        call(conversation, workspace, private_paths, &history).map_err(|error| error.to_string())
    }

    #[derive(serde::Serialize)]
    struct ScopedChats {
        scope: u64,
        #[serde(flatten)]
        list: ChatList,
    }

    #[tauri::command]
    fn list_chats(state: State<'_, Current>, workspace_id: String) -> Response<ScopedChats> {
        let current = state
            .lock()
            .map_err(|_| "Conversation state is unavailable.")?;
        let workspace = current
            .active
            .as_ref()
            .ok_or("Open a workspace folder first.")?;
        if workspace.record.id.to_string() != workspace_id {
            return Err("The conversation workspace changed.".into());
        }
        let history =
            HistoryStore::new(&current.chat, workspace).map_err(|error| error.to_string())?;
        let list = history.list().map_err(|error| error.to_string())?;
        Ok(ScopedChats {
            scope: current.chat_scope,
            list,
        })
    }

    #[tauri::command]
    async fn change_chat(
        app: AppHandle,
        scope: u64,
        chat_id: Option<u32>,
        action: ChatAction,
    ) -> Response<ChatList> {
        if matches!(action, ChatAction::Delete) {
            let id = chat_id.ok_or("Choose a chat.")?;
            return close_chat(app, scope, id, CloseAction::Delete).await;
        }
        let state = app.state::<Current>();
        let current = state
            .lock()
            .map_err(|_| "Conversation state is unavailable.")?;
        let workspace = chat_workspace(&current, scope)?;
        if current.rolling_back == Some(scope) {
            return Err("Provider sessions are being rolled back.".into());
        }
        if let Some(id) = chat_id {
            ensure_chat_available(&current, scope, id)?;
        }
        let history =
            HistoryStore::new(&current.chat, workspace).map_err(|error| error.to_string())?;
        history
            .change(chat_id, action)
            .map_err(|error| error.to_string())
    }

    #[tauri::command]
    fn conversation_history(
        state: State<'_, Current>,
        scope: u64,
        chat_id: u32,
    ) -> Response<Vec<Message>> {
        with_conversation(&state, scope, chat_id, |_, _, _, history| history.load())
    }

    #[tauri::command]
    fn chat_settings(
        state: State<'_, Current>,
        scope: u64,
        chat_id: u32,
    ) -> Response<ChatSettings> {
        with_conversation(&state, scope, chat_id, |_, _, _, history| {
            history.settings()
        })
    }

    #[tauri::command]
    fn save_chat_settings(
        state: State<'_, Current>,
        scope: u64,
        chat_id: u32,
        settings: ChatSettings,
    ) -> Response<()> {
        with_conversation(&state, scope, chat_id, |_, _, _, history| {
            history.save_settings(settings)
        })
    }

    #[tauri::command]
    async fn clear_conversation(app: AppHandle, scope: u64, chat_id: u32) -> Response<ChatList> {
        close_chat(app, scope, chat_id, CloseAction::Clear).await
    }

    enum CloseAction {
        Clear,
        Delete,
    }

    async fn close_chat(
        app: AppHandle,
        scope: u64,
        chat_id: u32,
        action: CloseAction,
    ) -> Response<ChatList> {
        tauri::async_runtime::spawn_blocking(move || {
            run_cursor_close(
                &app.state::<Current>(),
                scope,
                chat_id,
                action,
                offish::agent::CursorDrain::finish,
            )
        })
        .await
        .map_err(|_| "Could not finish closing the chat.")?
    }

    fn ensure_chat_available(current: &Runtime, scope: u64, chat_id: u32) -> Response<()> {
        if current.closing.contains(&(scope, chat_id)) {
            return Err("This chat is already closing.".into());
        }
        Ok(())
    }

    struct ClosingChat<'a> {
        state: &'a Current,
        key: (u64, u32),
    }

    impl Drop for ClosingChat<'_> {
        fn drop(&mut self) {
            let mut current = self.state.lock().unwrap_or_else(|error| error.into_inner());
            current.closing.remove(&self.key);
        }
    }

    fn run_cursor_close(
        state: &Current,
        scope: u64,
        chat_id: u32,
        action: CloseAction,
        finish: impl FnOnce(offish::agent::CursorDrain) -> io::Result<()>,
    ) -> Response<ChatList> {
        let (drain, generation) = {
            let mut current = state
                .lock()
                .map_err(|_| "Conversation state is unavailable.")?;
            let workspace = chat_workspace(&current, scope)?;
            if current.rolling_back == Some(scope) {
                return Err("Provider sessions are being rolled back.".into());
            }
            ensure_chat_available(&current, scope, chat_id)?;
            let history = HistoryStore::new(&current.chat, workspace)
                .map_err(|error| error.to_string())?
                .for_chat(chat_id);
            offish::agent::forget_fixture_chat(workspace, &history)
                .map_err(|error| error.to_string())?;
            let place = cursor_place(&history, workspace).map_err(|error| error.to_string())?;
            let generation = place.generation;
            let drain =
                offish::agent::CursorDrain::start(current.conversations.get_mut(&chat_id), place)
                    .map_err(|error| error.to_string())?;
            current.closing.insert((scope, chat_id));
            (drain, generation)
        };
        let _closing = ClosingChat {
            state,
            key: (scope, chat_id),
        };
        finish(drain).map_err(|error| error.to_string())?;
        let mut current = state
            .lock()
            .map_err(|_| "Conversation state is unavailable.")?;
        let workspace = chat_workspace(&current, scope)?;
        let history = HistoryStore::new(&current.chat, workspace)
            .map_err(|error| error.to_string())?
            .for_chat(chat_id);
        match action {
            CloseAction::Clear => {
                history
                    .clear_at_generation(generation)
                    .map_err(|error| error.to_string())?;
                history.list().map_err(|error| error.to_string())
            }
            CloseAction::Delete => {
                let list = history
                    .delete_at_generation(generation)
                    .map_err(|error| error.to_string())?;
                current.conversations.remove(&chat_id);
                Ok(list)
            }
        }
    }

    fn cursor_place(
        history: &offish::workspace::context::history::HistoryStore,
        workspace: &offish::workspaces::ActiveWorkspace,
    ) -> std::io::Result<offish::agent::cursor::Place> {
        Ok(offish::agent::cursor::Place {
            root: history.directory().to_owned(),
            workspace: workspace.record.id,
            chat: history.chat_id(),
            generation: history.generation()?,
        })
    }

    #[derive(Default)]
    struct ReviewControl(Mutex<Option<(u64, u32, Arc<AtomicBool>)>>);

    #[tauri::command]
    fn saved_document_review(
        state: State<'_, Current>,
        scope: u64,
        chat_id: u32,
        provider: String,
        change: Option<review::StatusChange>,
    ) -> Response<review::Saved> {
        let (accounts, cursor) = {
            let current = state.lock().map_err(|_| "Conversation unavailable.")?;
            (current.accounts.clone(), current.cursor_accounts.clone())
        };
        with_conversation(&state, scope, chat_id, |_, workspace, private, history| {
            review::saved(
                change, workspace, private, history, &provider, &accounts, &cursor,
            )
        })
    }

    #[tauri::command]
    fn stop_document_review(
        control: State<'_, ReviewControl>,
        scope: u64,
        chat_id: u32,
    ) -> Response<()> {
        let running = control.0.lock().map_err(|_| "Review unavailable.")?;
        if let Some((workspace, chat, stop)) = running.as_ref()
            && (*workspace, *chat) == (scope, chat_id)
        {
            stop.store(true, Ordering::Release);
        }
        Ok(())
    }

    #[tauri::command]
    async fn document_review_batch(
        app: AppHandle,
        scope: u64,
        chat_id: u32,
        request: review::Request,
    ) -> Response<review::Progress> {
        let control = app.state::<ReviewControl>();
        let stop = Arc::new(AtomicBool::new(false));
        {
            let mut running = control.0.lock().map_err(|_| "Review unavailable.")?;
            if running.is_some() {
                return Err("Another review batch is running.".into());
            }
            *running = Some((scope, chat_id, stop.clone()));
        }
        let handle = app.clone();
        let result = tauri::async_runtime::spawn_blocking(move || {
            let state = handle.state::<Current>();
            let (accounts, cursor) = {
                let current = state.lock().map_err(|_| "Conversation unavailable.")?;
                (current.accounts.clone(), current.cursor_accounts.clone())
            };
            let task =
                with_conversation(&state, scope, chat_id, |_, workspace, private, history| {
                    review::Task::prepare(workspace, private, history, request)
                })?;
            task.run(&accounts, &cursor, &stop)
                .map_err(|error| error.to_string())
        })
        .await;
        *control.0.lock().map_err(|_| "Review unavailable.")? = None;
        result.map_err(|_| "Review worker stopped.")?
    }

    #[tauri::command]
    async fn preview_provider_transfer(
        app: AppHandle,
        scope: u64,
        chat_id: u32,
        request: Request,
    ) -> Response<offish::agent::transfer::Preview> {
        tauri::async_runtime::spawn_blocking(move || {
            let state = app.state::<Current>();
            let (accounts, cursor) = {
                let current = state.lock().map_err(|_| "Conversation unavailable.")?;
                (current.accounts.clone(), current.cursor_accounts.clone())
            };
            with_conversation(
                &state,
                scope,
                chat_id,
                |chat, workspace, private, history| {
                    chat.preview_transfer(workspace, private, history, request, &accounts, &cursor)
                },
            )
        })
        .await
        .map_err(|_| "Could not preview the provider switch.")?
    }

    #[tauri::command]
    fn decline_provider_transfer(
        state: State<'_, Current>,
        scope: u64,
        chat_id: u32,
        token: String,
    ) -> Response<()> {
        with_conversation(&state, scope, chat_id, |chat, _, _, _| {
            chat.decline_transfer(&token);
            Ok(())
        })
    }

    #[tauri::command]
    async fn send_workspace_turn(
        app: AppHandle,
        scope: u64,
        chat_id: u32,
        request: Request,
        transfer: Option<offish::agent::transfer::Consent>,
    ) -> Response<Message> {
        tauri::async_runtime::spawn_blocking(move || {
            let state = app.state::<Current>();
            let (accounts, cursor_accounts) = {
                let current = state
                    .lock()
                    .map_err(|_| "Conversation state is unavailable.")?;
                (current.accounts.clone(), current.cursor_accounts.clone())
            };
            with_conversation(
                &state,
                scope,
                chat_id,
                |conversation, workspace, private, history| {
                    if let Some(consent) = transfer {
                        return conversation.send_transfer(
                            workspace,
                            private,
                            history,
                            request,
                            consent,
                            (&accounts, &cursor_accounts),
                        );
                    }
                    conversation.send_workspace_turn(
                        workspace,
                        private,
                        request,
                        history,
                        &accounts,
                        &cursor_accounts,
                    )
                },
            )
        })
        .await
        .map_err(|_| "Could not send this message.")?
    }

    #[tauri::command]
    async fn prepare_agent_turn(
        app: AppHandle,
        scope: u64,
        chat_id: u32,
        request: Request,
    ) -> Response<Prepared> {
        tauri::async_runtime::spawn_blocking(move || {
            let state = app.state::<Current>();
            let cursor_accounts = state
                .lock()
                .map_err(|_| "Conversation state is unavailable.")?
                .cursor_accounts
                .clone();
            with_conversation(
                &state,
                scope,
                chat_id,
                |conversation, workspace, private, history| {
                    conversation.prepare_in_chat_with_cursor(
                        workspace,
                        private,
                        request,
                        history,
                        Some(&cursor_accounts),
                    )
                },
            )
        })
        .await
        .map_err(|_| "Could not prepare context.")?
    }

    #[tauri::command]
    fn approve_agent_turn(
        state: State<'_, Current>,
        scope: u64,
        chat_id: u32,
        id: String,
        fixture_access: Option<FixtureAccess>,
    ) -> Response<Message> {
        let (accounts, cursor_accounts) = {
            let current = state
                .lock()
                .map_err(|_| "Conversation state is unavailable.")?;
            (current.accounts.clone(), current.cursor_accounts.clone())
        };
        with_conversation(
            &state,
            scope,
            chat_id,
            |conversation, workspace, private, history| {
                conversation.approve_with_fixture_access(
                    &id,
                    workspace,
                    private,
                    history,
                    Some(&accounts),
                    Some(&cursor_accounts),
                    fixture_access,
                )
            },
        )
    }

    async fn account_operation<T: Send + 'static>(
        state: State<'_, Current>,
        run: impl FnOnce(&AccountStore) -> io::Result<T> + Send + 'static,
    ) -> Response<T> {
        if offish::agent::native_fixture_enabled() {
            return Err(
                "ChatGPT account operations are unavailable in native session fixture mode.".into(),
            );
        }
        let accounts = state
            .lock()
            .map_err(|_| "ChatGPT account state is unavailable.")?
            .accounts
            .clone();
        tauri::async_runtime::spawn_blocking(move || {
            run(&accounts).map_err(|error| error.to_string())
        })
        .await
        .map_err(|_| "The ChatGPT account operation failed.")?
    }

    #[tauri::command]
    fn native_fixture_status(state: State<'_, Current>) -> Option<serde_json::Value> {
        if !offish::agent::native_fixture_enabled() {
            return None;
        }
        let Ok(current) = state.lock() else {
            return Some(serde_json::json!(false));
        };
        let Some(workspace) = current.active.as_ref() else {
            return Some(serde_json::json!(false));
        };
        let history = HistoryStore::new(&current.chat, workspace).ok();
        Some(match history {
            Some(history)
                if offish::agent::native_fixture_access(workspace, &history).is_some() =>
            {
                serde_json::json!("editing")
            }
            Some(history) => {
                serde_json::json!(offish::agent::native_fixture_ready(workspace, &history))
            }
            None => serde_json::json!(false),
        })
    }

    #[tauri::command]
    fn revoke_native_fixture_access(
        state: State<'_, Current>,
        scope: u64,
        chat_id: u32,
        grant: FixtureScope,
    ) -> Response<()> {
        let mut current = state
            .lock()
            .map_err(|_| "Conversation state is unavailable.")?;
        chat_workspace(&current, scope)?;
        let Runtime {
            active,
            chat,
            conversations,
            ..
        } = &mut *current;
        let workspace = active.as_ref().ok_or("Open a workspace folder first.")?;
        let history = HistoryStore::new(chat, workspace).map_err(|error| error.to_string())?;
        let authorized = history.clone().for_chat(chat_id);
        authorized.load().map_err(|error| error.to_string())?;
        offish::agent::revoke_fixture_access(workspace, &authorized, grant)
            .map_err(|error| error.to_string())?;
        // The prototype conservatively invalidates prepared document turns whenever policy changes.
        for (&id, conversation) in conversations.iter_mut() {
            conversation
                .revoke_fixture_turn(&history.clone().for_chat(id))
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    #[tauri::command]
    async fn chatgpt_connected(state: State<'_, Current>) -> Response<bool> {
        account_operation(state, AccountStore::connected).await
    }

    #[derive(serde::Serialize)]
    #[serde(untagged)]
    enum DiscoveryError {
        Message(String),
        RuntimeUnavailable { runtime_unavailable: String },
    }

    #[tauri::command]
    async fn provider_models(
        state: State<'_, Current>,
        driver: Provider,
    ) -> Result<offish::agent::provider::ModelCatalog, DiscoveryError> {
        let (codex, cursor) = {
            let current = state
                .lock()
                .map_err(|_| DiscoveryError::Message("Provider state is unavailable.".into()))?;
            (current.accounts.clone(), current.cursor_accounts.clone())
        };
        tauri::async_runtime::spawn_blocking(move || {
            offish::agent::connector::models(driver, &codex, &cursor)
        })
        .await
        .map_err(|_| DiscoveryError::Message("Model discovery failed.".into()))?
        .map_err(|error| {
            if error.kind() == io::ErrorKind::Unsupported {
                DiscoveryError::RuntimeUnavailable {
                    runtime_unavailable: error.to_string(),
                }
            } else {
                DiscoveryError::Message(error.to_string())
            }
        })
    }

    #[tauri::command]
    async fn connect_chatgpt(state: State<'_, Current>) -> Response<()> {
        account_operation(state, |accounts| {
            offish::agent::codex::check_app_server()?;
            accounts.connect()
        })
        .await
    }

    #[tauri::command]
    async fn disconnect_chatgpt(state: State<'_, Current>) -> Response<()> {
        account_operation(state, AccountStore::disconnect).await
    }

    async fn cursor_account_operation<T: Send + 'static>(
        state: State<'_, Current>,
        run: impl FnOnce(&CursorAccountStore) -> io::Result<T> + Send + 'static,
    ) -> Response<T> {
        if offish::agent::native_fixture_enabled() {
            return Err(
                "Cursor account operations are unavailable in native session fixture mode.".into(),
            );
        }
        let accounts = state
            .lock()
            .map_err(|_| "Cursor account state is unavailable.")?
            .cursor_accounts
            .clone();
        tauri::async_runtime::spawn_blocking(move || {
            run(&accounts).map_err(|error| error.to_string())
        })
        .await
        .map_err(|_| "The Cursor account operation failed.")?
    }

    #[tauri::command]
    async fn opencode_connected() -> Response<bool> {
        #[cfg(target_os = "linux")]
        {
            use offish::agent::acp::auth;
            tauri::async_runtime::spawn_blocking(move || auth::connected())
                .await
                .map_err(|_| "OpenCode account operation failed.")?
                .map_err(|e| e.to_string())
        }
        #[cfg(not(target_os = "linux"))]
        Err("OpenCode currently requires Linux.".into())
    }

    #[tauri::command]
    async fn connect_opencode() -> Response<serde_json::Value> {
        #[cfg(target_os = "linux")]
        {
            use offish::agent::acp::auth;
            tauri::async_runtime::spawn_blocking(move || {
                auth::begin().map(|challenge| serde_json::json!(challenge))
            })
            .await
            .map_err(|_| "OpenCode account operation failed.")?
            .map_err(|e| e.to_string())
        }
        #[cfg(not(target_os = "linux"))]
        Err("OpenCode currently requires Linux.".into())
    }

    #[tauri::command]
    async fn poll_opencode_login(id: u64) -> Response<bool> {
        #[cfg(target_os = "linux")]
        {
            use offish::agent::acp::auth;
            tauri::async_runtime::spawn_blocking(move || auth::poll(id))
                .await
                .map_err(|_| "OpenCode account operation failed.")?
                .map_err(|e| e.to_string())
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = id;
            Err("OpenCode currently requires Linux.".into())
        }
    }

    #[tauri::command]
    async fn use_public_opencode() -> Response<()> {
        #[cfg(target_os = "linux")]
        {
            use offish::agent::acp::auth;
            tauri::async_runtime::spawn_blocking(move || auth::public())
                .await
                .map_err(|_| "OpenCode account operation failed.")?
                .map_err(|e| e.to_string())
        }
        #[cfg(not(target_os = "linux"))]
        Err("OpenCode currently requires Linux.".into())
    }

    #[tauri::command]
    async fn disconnect_opencode() -> Response<()> {
        #[cfg(target_os = "linux")]
        {
            use offish::agent::acp::auth;
            tauri::async_runtime::spawn_blocking(move || auth::disconnect())
                .await
                .map_err(|_| "OpenCode account operation failed.")?
                .map_err(|e| e.to_string())
        }
        #[cfg(not(target_os = "linux"))]
        Err("OpenCode currently requires Linux.".into())
    }

    #[tauri::command]
    fn cancel_opencode_login(id: u64) {
        #[cfg(target_os = "linux")]
        offish::agent::acp::auth::cancel(id);
        #[cfg(not(target_os = "linux"))]
        let _ = id;
    }

    #[tauri::command]
    async fn cursor_connected(state: State<'_, Current>) -> Response<bool> {
        cursor_account_operation(state, CursorAccountStore::connected).await
    }

    #[tauri::command]
    async fn connect_cursor(state: State<'_, Current>) -> Response<()> {
        cursor_account_operation(state, |accounts| {
            offish::agent::cursor::check_runtime()?;
            accounts.connect()
        })
        .await
    }

    #[tauri::command]
    async fn disconnect_cursor(state: State<'_, Current>) -> Response<()> {
        cursor_account_operation(state, CursorAccountStore::disconnect).await
    }

    #[tauri::command]
    fn poll_agent_turn(
        state: State<'_, Current>,
        scope: u64,
        chat_id: u32,
        id: String,
    ) -> Response<Update> {
        with_conversation(
            &state,
            scope,
            chat_id,
            |conversation, workspace, private, history| {
                conversation.poll(&id, workspace, private, history)
            },
        )
    }

    #[tauri::command]
    async fn cancel_agent_turn(
        state: State<'_, Current>,
        scope: u64,
        chat_id: u32,
        id: String,
    ) -> Response<Option<Message>> {
        let started = {
            let mut current = state
                .lock()
                .map_err(|_| "Conversation state is unavailable.")?;
            chat_workspace(&current, scope)?;
            if current.rolling_back == Some(scope) {
                return Err("Provider sessions are being rolled back.".into());
            }
            ensure_chat_available(&current, scope, chat_id)?;
            let Runtime {
                active,
                chat,
                conversations,
                ..
            } = &mut *current;
            let workspace = active.as_ref().ok_or("Open a workspace folder first.")?;
            let history = HistoryStore::new(chat, workspace)
                .map_err(|error| error.to_string())?
                .for_chat(chat_id);
            let conversation = match conversations.entry(chat_id) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    history.load().map_err(|error| error.to_string())?;
                    entry.insert(Conversation::default())
                }
            };
            conversation
                .begin_cancel(&id, &history)
                .map(|start| (start, history))
                .map_err(|error| error.to_string())?
        };
        match started {
            (offish::agent::CancelStart::Ready(message), _) => Ok(message),
            (offish::agent::CancelStart::Draining(drain), history) => {
                tauri::async_runtime::spawn_blocking(move || drain.finish(&history))
                    .await
                    .map_err(|_| "Could not cancel this turn.")?
                    .map_err(|error| error.to_string())
            }
        }
    }

    #[tauri::command]
    fn resolve_agent_creation(
        state: State<'_, Current>,
        id: String,
        accept: bool,
    ) -> Response<Option<offish::agent::Created>> {
        let mut current = state
            .lock()
            .map_err(|_| "Conversation state is unavailable.")?;
        let Runtime {
            active,
            chat,
            conversations,
            private_paths,
            creation_receipt,
            ..
        } = &mut *current;
        let workspace = active.as_ref().ok_or("Open a workspace folder first.")?;
        let (owner, conversation) = conversations
            .iter_mut()
            .find(|(_, chat)| chat.owns_creation(&id))
            .ok_or("This file proposal has expired.")?;
        HistoryStore::new(chat, workspace)
            .and_then(|store| store.for_chat(*owner).load())
            .map_err(|error| error.to_string())?;
        let result = conversation
            .resolve_creation(&id, accept, workspace, private_paths)
            .map_err(|error| error.to_string())?;
        if result.is_some() {
            *creation_receipt = conversation.take_creation_receipt();
        }
        Ok(result)
    }

    #[tauri::command]
    fn undo_agent_creation(
        state: State<'_, Current>,
        path: String,
    ) -> Response<offish::agent::Created> {
        let mut current = state
            .lock()
            .map_err(|_| "Conversation state is unavailable.")?;
        let Runtime {
            active,
            creation_receipt,
            ..
        } = &mut *current;
        let workspace = active.as_ref().ok_or("Open a workspace folder first.")?;
        let receipt = creation_receipt
            .as_ref()
            .ok_or("The creation undo action has expired.")?;
        let result = receipt
            .undo(workspace, &path)
            .map_err(|error| error.to_string())?;
        *creation_receipt = None;
        Ok(result)
    }

    #[tauri::command]
    fn resolve_agent_changeset(
        state: State<'_, Current>,
        id: String,
        accept: bool,
    ) -> Response<Option<offish::workspace::review::changesets::Status>> {
        let mut current = state
            .lock()
            .map_err(|_| "Conversation state is unavailable.")?;
        let Runtime {
            active,
            chat,
            conversations,
            private_paths,
            recovery,
            ..
        } = &mut *current;
        let workspace = active.as_ref().ok_or("Open a workspace folder first.")?;
        let (owner, conversation) = conversations
            .iter_mut()
            .find(|(_, chat)| chat.owns_changeset(&id))
            .ok_or("This changeset proposal has expired.")?;
        HistoryStore::new(chat, workspace)
            .and_then(|store| store.for_chat(*owner).load())
            .map_err(|error| error.to_string())?;
        let history = HistoryStore::new(chat, workspace)
            .map_err(|error| error.to_string())?
            .for_chat(*owner);
        conversation
            .resolve_changeset(&id, accept, workspace, private_paths, recovery, &history)
            .map_err(|error| error.to_string())
    }

    #[tauri::command]
    fn recover_workspace_changeset(
        state: State<'_, Current>,
        retry: bool,
    ) -> Response<Option<offish::workspace::review::changesets::Status>> {
        let current = state
            .lock()
            .map_err(|_| "Workspace state is unavailable.")?;
        let workspace = current
            .active
            .as_ref()
            .ok_or("Open a workspace folder first.")?;
        offish::workspace::review::changesets::Store::open(&current.recovery, workspace)
            .and_then(|store| {
                if retry {
                    store.recover(workspace, &current.private_paths)
                } else {
                    store.status()
                }
            })
            .map_err(|error| error.to_string())
    }

    #[tauri::command]
    fn keep_interrupted_changeset(state: State<'_, Current>, id: String) -> Response<()> {
        let current = state
            .lock()
            .map_err(|_| "Workspace state is unavailable.")?;
        let workspace = current
            .active
            .as_ref()
            .ok_or("Open a workspace folder first.")?;
        offish::workspace::review::changesets::Store::open(&current.recovery, workspace)
            .and_then(|store| store.keep_current(workspace, &current.private_paths, &id))
            .map_err(|error| error.to_string())
    }

    #[tauri::command]
    fn undo_workspace_changeset(state: State<'_, Current>, id: String) -> Response<()> {
        let current = state
            .lock()
            .map_err(|_| "Workspace state is unavailable.")?;
        let workspace = current
            .active
            .as_ref()
            .ok_or("Open a workspace folder first.")?;
        offish::workspace::review::changesets::Store::open(&current.recovery, workspace)
            .and_then(|store| store.undo(workspace, &current.private_paths, &id))
            .map_err(|error| error.to_string())
    }

    fn with_workspace<T>(
        state: State<'_, Current>,
        call: impl FnOnce(&ActiveWorkspace) -> io::Result<T>,
    ) -> Response<T> {
        let current = state.lock().map_err(|error| error.to_string())?;
        call(
            current
                .active
                .as_ref()
                .ok_or("Open a workspace folder first.")?,
        )
        .map_err(|error| error.to_string())
    }

    fn with_root<T>(
        state: State<'_, Current>,
        path: &str,
        call: impl FnOnce(&Workspace, &str) -> io::Result<T>,
    ) -> Response<T> {
        with_workspace(state, |workspace| {
            let (_, root, relative) = workspace.route(path)?;
            call(root, relative)
        })
    }

    #[cfg(windows)]
    async fn pick_paths(
        app: &AppHandle,
        title: &'static str,
        folder: bool,
        multiple: bool,
        initial_folder: Option<PathBuf>,
    ) -> Response<Option<Vec<PathBuf>>> {
        let (send, mut receive) = tauri::async_runtime::channel(1);
        let owner = app.get_webview_window("main");
        app.run_on_main_thread(move || {
            let owner = owner.and_then(|window| window.hwnd().ok());
            let filter = match title {
                "Choose a Word document" => Some(("Word documents", "*.docx")),
                "Choose a DOCX export template" => Some(("DOCX reference documents", "*.docx")),
                "Choose a PDF" => Some(("PDF documents", "*.pdf")),
                "Choose a CSS print stylesheet" => Some(("CSS print stylesheets", "*.css")),
                _ => None,
            };
            let _ = send.try_send(crate::windows_shell::pick(
                owner,
                title,
                folder,
                multiple,
                initial_folder.as_deref(),
                filter,
            ));
        })
        .map_err(|error| error.to_string())?;
        receive
            .recv()
            .await
            .ok_or_else(|| "File chooser closed.".to_string())?
    }

    #[cfg(target_os = "linux")]
    async fn pick_paths(
        app: &AppHandle,
        title: &'static str,
        folder: bool,
        multiple: bool,
        initial_folder: Option<PathBuf>,
    ) -> Response<Option<Vec<PathBuf>>> {
        let action = if folder {
            gtk::FileChooserAction::SelectFolder
        } else {
            gtk::FileChooserAction::Open
        };
        pick_gtk_paths(app, title, action, multiple, initial_folder, None).await
    }

    #[cfg(target_os = "linux")]
    async fn pick_gtk_paths(
        app: &AppHandle,
        title: &'static str,
        action: gtk::FileChooserAction,
        multiple: bool,
        initial_folder: Option<PathBuf>,
        filename: Option<String>,
    ) -> Response<Option<Vec<PathBuf>>> {
        let (send, receive) = tauri::async_runtime::channel(1);
        let owner = app.get_webview_window("main");
        app.run_on_main_thread(move || {
            let parent = owner.and_then(|window| window.gtk_window().ok());
            let picker = gtk::FileChooserNative::new(
                Some(title),
                parent.as_ref(),
                action,
                Some(if filename.is_some() { "Save" } else { "Open" }),
                Some("Cancel"),
            );
            picker.set_modal(true);
            picker.set_select_multiple(multiple);
            if let Some(folder) = initial_folder {
                picker.set_current_folder(folder);
            }
            if let Some(filename) = filename {
                picker.set_current_name(&filename);
                picker.set_do_overwrite_confirmation(false);
            }
            if title == "Choose a Word document" || title == "Choose a DOCX export template" {
                let filter = gtk::FileFilter::new();
                filter.set_name(Some(if title == "Choose a DOCX export template" {
                    "DOCX reference documents"
                } else {
                    "Word documents"
                }));
                filter.add_mime_type(
                    "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
                );
                filter.add_pattern("*.docx");
                filter.add_pattern("*.DOCX");
                picker.add_filter(filter);
            }
            if title == "Choose a CSS print stylesheet" {
                let filter = gtk::FileFilter::new();
                filter.set_name(Some("CSS print stylesheets"));
                filter.add_mime_type("text/css");
                filter.add_pattern("*.css");
                filter.add_pattern("*.CSS");
                picker.add_filter(filter);
            }
            if title == "Choose a PDF" {
                let filter = gtk::FileFilter::new();
                filter.set_name(Some("PDF documents"));
                filter.add_mime_type("application/pdf");
                filter.add_pattern("*.pdf");
                filter.add_pattern("*.PDF");
                picker.add_filter(filter);
            }
            let retained = std::rc::Rc::new(std::cell::RefCell::new(Some(picker.clone())));
            picker.connect_response(move |picker, response| {
                let result = if response == gtk::ResponseType::Accept {
                    let paths = picker.filenames();
                    if paths.is_empty() {
                        Err("Choose a local file or folder.".to_string())
                    } else {
                        Ok(Some(paths))
                    }
                } else {
                    Ok(None)
                };
                let _ = send.try_send(result);
                picker.hide();
                retained.borrow_mut().take();
            });
            picker.show();
        })
        .map_err(|error| error.to_string())?;
        let mut receive = receive;
        receive
            .recv()
            .await
            .ok_or_else(|| "File chooser closed.".to_string())?
    }

    #[tauri::command]
    async fn choose_folder(app: AppHandle) -> Response<Option<FolderResult>> {
        select_workspace(&app, "Open workspace folder", false, FolderAction::Open).await
    }

    #[tauri::command]
    async fn create_workspace(app: AppHandle) -> Response<Option<FolderResult>> {
        select_workspace(&app, "Create workspace", true, FolderAction::Open).await
    }

    #[tauri::command]
    async fn add_workspace_folders(app: AppHandle) -> Response<Option<FolderResult>> {
        select_workspace(&app, "Add folders to workspace", true, FolderAction::Add).await
    }

    async fn select_workspace(
        app: &AppHandle,
        title: &'static str,
        multiple: bool,
        action: FolderAction,
    ) -> Response<Option<FolderResult>> {
        let state = app.state::<Current>();
        let scope = state.lock().map_err(|error| error.to_string())?.chat_scope;
        let Some(paths) = pick_paths(app, title, true, multiple, None).await? else {
            return Ok(None);
        };
        let mut current = state.lock().map_err(|error| error.to_string())?;
        if current.chat_scope != scope {
            return Err("The workspace changed. Choose the folders again.".into());
        }
        current
            .request_folders(paths, action)
            .map(Some)
            .map_err(|error| error.to_string())
    }

    #[tauri::command]
    fn confirm_workspace_folders(
        state: State<'_, Current>,
        accepted: bool,
        suppress: bool,
    ) -> Response<Option<FolderResult>> {
        let mut current = state.lock().map_err(|error| error.to_string())?;
        current
            .confirm_folders(accepted, suppress)
            .map_err(|error| error.to_string())
    }

    #[tauri::command]
    fn workspace_ai_notice(state: State<'_, Current>, show: Option<bool>) -> Response<bool> {
        let current = state.lock().map_err(|error| error.to_string())?;
        if let Some(show) = show {
            current.catalog.update(|catalog| {
                catalog.suppress_workspace_ai_notice = !show;
                Ok(show)
            })
        } else {
            current
                .catalog
                .load()
                .map(|catalog| !catalog.suppress_workspace_ai_notice)
        }
        .map_err(|error| error.to_string())
    }

    #[tauri::command]
    fn markdown_preview(state: State<'_, Current>, style: Option<String>) -> Response<String> {
        let current = state.lock().map_err(|error| error.to_string())?;
        if let Some(style) = style {
            let preview =
                MarkdownPreview::parse(&style).ok_or("Choose WYSIWYG or Markdown Visible.")?;
            current
                .catalog
                .update(|catalog| {
                    catalog.markdown_preview = preview;
                    Ok(())
                })
                .map_err(|error| error.to_string())?;
            return Ok(preview.as_str().to_string());
        }
        current
            .catalog
            .load()
            .map(|catalog| catalog.markdown_preview.as_str().to_string())
            .map_err(|error| error.to_string())
    }

    #[tauri::command]
    fn remove_workspace_root(state: State<'_, Current>, path: String) -> Response<String> {
        let mut current = state.lock().map_err(|error| error.to_string())?;
        match &current.import_job {
            Some(ActiveImport::Docx(_)) => {
                return Err("Wait for the DOCX import to finish.".into());
            }
            Some(ActiveImport::Pdf(_)) => {
                return Err("Wait for the PDF import to finish.".into());
            }
            None => {}
        }
        let workspace = current.active.as_ref().ok_or("Open a workspace first.")?;
        if offish::workspace::review::changesets::Store::open(&current.recovery, workspace)
            .and_then(|store| store.status())
            .ok()
            .flatten()
            .is_some_and(|status| {
                status.conflict.is_some()
                    && status
                        .paths
                        .iter()
                        .any(|file| file.split('/').next() == Some(&path))
            })
        {
            return Err("Resolve the interrupted changeset before removing this folder.".into());
        }
        let (id, position) = workspace
            .root_position(&path)
            .map_err(|error| error.to_string())?;
        let record = current
            .catalog
            .update(|catalog| catalog.remove_root(&workspace.record, id))
            .map_err(|error| error.to_string())?;
        let name = record.name();
        if let Some(workspace) = current.active.as_mut() {
            workspace.remove_root(record, position);
        }
        #[cfg(target_os = "linux")]
        current.revoke_export();
        for (_, mut conversation) in current.conversations.drain() {
            conversation.revoke();
        }
        current.chat_scope += 1;
        current.creation_receipt = None;
        current.search = Arc::default();
        current.docx_selection = None;
        current.pdf_selection = None;
        Ok(name)
    }

    #[tauri::command]
    fn open_saved_workspace(state: State<'_, Current>, id: u64) -> Response<String> {
        let mut current = state.lock().map_err(|error| error.to_string())?;
        let record = current
            .catalog
            .update(|catalog| catalog.reopen(id))
            .map_err(|error| error.to_string())?;
        Ok(current.activate(record))
    }

    #[tauri::command]
    fn rename_workspace(state: State<'_, Current>, name: String) -> Response<String> {
        let mut current = state.lock().map_err(|error| error.to_string())?;
        let Runtime {
            active, catalog, ..
        } = &mut *current;
        let active = active.as_mut().ok_or("Open a workspace first.")?;
        let name = catalog
            .update(|catalog| catalog.rename(active.record.id, &name))
            .map_err(|error| error.to_string())?;
        active.record.custom_name = Some(name.clone());
        Ok(name)
    }

    #[tauri::command]
    fn close_workspace(state: State<'_, Current>) -> Response<()> {
        let mut current = state.lock().map_err(|error| error.to_string())?;
        current
            .catalog
            .update(|catalog| {
                catalog.last = None;
                Ok(())
            })
            .map_err(|error| error.to_string())?;
        current.replace_workspace(None);
        Ok(())
    }

    #[derive(serde::Serialize)]
    struct PickedFile {
        workspace: String,
        path: String,
        switched: bool,
    }

    #[tauri::command]
    async fn choose_file(
        app: AppHandle,
        preserve_workspace: bool,
    ) -> Response<Option<FolderResult>> {
        let Some(path) = pick_paths(&app, "Open file", false, false, None)
            .await?
            .and_then(|mut paths| paths.pop())
        else {
            return Ok(None);
        };
        let state = app.state::<Current>();
        let mut current = state.lock().map_err(|error| error.to_string())?;
        if let Some(workspace) = current.active.as_ref() {
            if let Some(relative) = workspace
                .selected_file(&path)
                .map_err(|error| error.to_string())?
            {
                return Ok(Some(FolderResult::File(PickedFile {
                    workspace: workspace.record.name(),
                    path: relative,
                    switched: false,
                })));
            }
            if preserve_workspace {
                return Err(
                    "Save or close your unsaved tabs before opening a file outside this workspace."
                        .into(),
                );
            }
        }
        let parent = path
            .parent()
            .ok_or("The selected file has no containing folder.")?;
        current
            .request_folders(vec![parent.into()], FolderAction::OpenFile(path))
            .map(Some)
            .map_err(|error| error.to_string())
    }

    #[derive(serde::Serialize)]
    struct PickedDocx {
        source: String,
        label: String,
    }

    #[cfg(target_os = "linux")]
    #[derive(serde::Serialize)]
    struct ChosenExport {
        id: u64,
        label: String,
        overwrite: bool,
    }

    #[cfg(target_os = "linux")]
    fn export_source(workspace: &ActiveWorkspace, route: &str, base: &str) -> Response<PathBuf> {
        let (root_key, _) = route
            .split_once('/')
            .ok_or("Choose a saved Markdown file to export.")?;
        let (_, root_position) = workspace
            .root_position(root_key)
            .map_err(|error| error.to_string())?;
        let (_, root, relative) = workspace.route(route).map_err(|error| error.to_string())?;
        let relative_path = std::path::Path::new(relative);
        if !relative_path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| {
                ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("markdown")
            })
        {
            return Err("Choose a saved Markdown file to export.".into());
        }
        let document = root.read(relative).map_err(|error| error.to_string())?;
        if document.revision != base || document.text.is_none() {
            return Err(
                "The saved Markdown changed. Reload it and choose the export again.".into(),
            );
        }
        Ok(workspace.record.roots[root_position].join(relative_path))
    }

    #[tauri::command]
    fn list_export_templates(
        state: State<'_, Current>,
        format: export::Format,
    ) -> Response<Vec<export_templates::TemplateInfo>> {
        let current = state.lock().map_err(|error| error.to_string())?;
        current
            .templates
            .list(format)
            .map_err(|error| error.to_string())
    }

    #[tauri::command]
    fn check_export_template(
        state: State<'_, Current>,
        format: export::Format,
        id: String,
    ) -> Response<String> {
        let current = state.lock().map_err(|error| error.to_string())?;
        current
            .templates
            .resolve(format, &id)
            .map(|template| template.label)
            .map_err(|error| error.to_string())
    }

    #[tauri::command]
    fn remove_export_template(state: State<'_, Current>, id: String) -> Response<()> {
        let current = state.lock().map_err(|error| error.to_string())?;
        current
            .templates
            .remove(&id)
            .map_err(|error| error.to_string())
    }

    #[tauri::command]
    async fn import_export_template(
        app: AppHandle,
        state: State<'_, Current>,
        format: export::Format,
    ) -> Response<Option<export_templates::TemplateInfo>> {
        let title = match format {
            export::Format::Docx => "Choose a DOCX export template",
            export::Format::Pdf => "Choose a CSS print stylesheet",
        };
        let Some(path) = pick_paths(&app, title, false, false, None)
            .await?
            .and_then(|mut paths| paths.pop())
        else {
            return Ok(None);
        };
        let library = {
            let current = state.lock().map_err(|error| error.to_string())?;
            current.templates.clone()
        };
        tauri::async_runtime::spawn_blocking(move || library.import_file(format, &path))
            .await
            .map_err(|error| error.to_string())?
            .map(Some)
            .map_err(|error| error.to_string())
    }

    #[cfg(target_os = "linux")]
    #[tauri::command]
    async fn choose_export_destination(
        app: AppHandle,
        state: State<'_, Current>,
        source: String,
        base: String,
        format: export::Format,
        template: String,
    ) -> Response<Option<ChosenExport>> {
        let (id, scope, source_file) = {
            let mut current = state.lock().map_err(|error| error.to_string())?;
            if current.export_job.is_some() {
                return Err("An export is already running.".into());
            }
            let workspace = current.active.as_ref().ok_or("Open a workspace first.")?;
            let source_file = export_source(workspace, &source, &base)?;
            current
                .templates
                .resolve(format, &template)
                .map_err(|error| error.to_string())?;
            current.export_selection = None;
            current.next_export_selection = current
                .next_export_selection
                .checked_add(1)
                .ok_or("Export selection limit reached.")?;
            (
                current.next_export_selection,
                current.chat_scope,
                source_file,
            )
        };
        let title = match format {
            export::Format::Docx => "Export DOCX",
            export::Format::Pdf => "Export PDF",
        };
        let filename = source_file.with_extension(format.extension());
        let Some(path) = pick_gtk_paths(
            &app,
            title,
            gtk::FileChooserAction::Save,
            false,
            source_file.parent().map(PathBuf::from),
            filename
                .file_name()
                .map(|name| name.to_string_lossy().into_owned()),
        )
        .await?
        .and_then(|mut paths| paths.pop()) else {
            return Ok(None);
        };
        tauri::async_runtime::spawn_blocking(move || {
            let state = app.state::<Current>();
            let mut current = state.lock().map_err(|error| error.to_string())?;
            if current.next_export_selection != id || current.export_job.is_some() {
                return Err("The destination selection expired. Choose the export again.".into());
            }
            let workspace = current.active.as_ref().ok_or("Open a workspace first.")?;
            if current.chat_scope != scope
                || export_source(workspace, &source, &base)? != source_file
            {
                return Err("The workspace changed. Choose the export again.".into());
            }
            current
                .templates
                .resolve(format, &template)
                .map_err(|error| error.to_string())?;
            let mut protected = current.private_paths.clone();
            protected.push(source_file);
            let destination = Destination::prepare(&path, format.extension(), &protected)
                .map_err(|error| error.to_string())?;
            let chosen = ChosenExport {
                id,
                label: destination.path().display().to_string(),
                overwrite: destination.exists(),
            };
            current.export_selection = Some(ExportSelection {
                id,
                scope,
                source,
                base,
                format,
                template,
                destination,
            });
            Ok(Some(chosen))
        })
        .await
        .map_err(|error| error.to_string())?
    }

    #[cfg(target_os = "linux")]
    #[tauri::command]
    async fn export_document(
        app: AppHandle,
        state: State<'_, Current>,
        id: u64,
        overwrite: bool,
    ) -> Response<export::Report> {
        let control = ImportControl::labelled("Export");
        let selection = {
            let mut current = state.lock().map_err(|error| error.to_string())?;
            if current.export_job.is_some() {
                return Err("An export is already running.".into());
            }
            let chosen = current
                .export_selection
                .as_ref()
                .filter(|selection| selection.id == id && selection.scope == current.chat_scope)
                .ok_or("The destination selection expired. Choose the export again.")?;
            if chosen.destination.exists() != overwrite {
                return Err(
                    "Confirm replacement of the selected existing file before exporting.".into(),
                );
            }
            let chosen = current
                .export_selection
                .take()
                .expect("validated selection");
            current.export_job = Some((id, control.clone()));
            chosen
        };
        let result = tauri::async_runtime::spawn_blocking(move || {
            let state = app.state::<Current>();
            let ExportSelection {
                scope,
                source,
                base,
                format,
                template,
                destination,
                ..
            } = selection;
            let (root, relative, private, applied) = {
                let current = state.lock().map_err(|error| error.to_string())?;
                let workspace = current
                    .active
                    .as_ref()
                    .filter(|_| current.chat_scope == scope)
                    .ok_or("The workspace changed. Choose the export again.")?;
                let (_, root, relative) = workspace
                    .route(&source)
                    .map_err(|error| error.to_string())?;
                let applied = current
                    .templates
                    .resolve(format, &template)
                    .map_err(|error| error.to_string())?;
                (
                    root.try_clone().map_err(|error| error.to_string())?,
                    relative.to_owned(),
                    current.private_paths.clone(),
                    applied,
                )
            };
            let snapshot = export::snapshot_in_root(&root, &private, &relative, &base)
                .map_err(|error| error.to_string())?;
            let rendered = export::render(snapshot, format, &applied, &control)
                .map_err(|error| error.to_string())?;
            let staged = destination
                .stage(&rendered.bytes, &control)
                .map_err(|error| error.to_string())?;
            let current = state.lock().map_err(|error| error.to_string())?;
            let workspace = current
                .active
                .as_ref()
                .filter(|_| current.chat_scope == scope)
                .ok_or("The workspace changed. Choose the export again.")?;
            export_source(workspace, &source, &base)?;
            staged
                .publish(overwrite, &control)
                .map_err(|error| error.to_string())?;
            Ok(rendered.report)
        })
        .await;
        if let Ok(mut current) = state.lock() {
            current.export_job = None;
        }
        result.map_err(|error| error.to_string())?
    }

    #[cfg(target_os = "linux")]
    #[tauri::command]
    fn cancel_export(state: State<'_, Current>, id: u64) -> Response<()> {
        let mut current = state.lock().map_err(|error| error.to_string())?;
        if current
            .export_selection
            .as_ref()
            .is_some_and(|selection| selection.id == id)
        {
            current.export_selection = None;
        }
        if let Some((_, control)) = current.export_job.as_ref().filter(|(job, _)| *job == id) {
            control.cancel().map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    #[tauri::command]
    async fn choose_docx(
        app: AppHandle,
        state: State<'_, Current>,
    ) -> Response<Option<PickedDocx>> {
        let (scope, initial_folder) = {
            let current = state.lock().map_err(|error| error.to_string())?;
            let active = current.active.as_ref().ok_or("Open a workspace first.")?;
            (
                current.chat_scope,
                active
                    .available_roots()
                    .next()
                    .map(|(_, root)| PathBuf::from(&root.name)),
            )
        };
        let Some(path) = pick_paths(&app, "Choose a Word document", false, false, initial_folder)
            .await?
            .and_then(|mut paths| paths.pop())
        else {
            return Ok(None);
        };
        let parent = path.parent().ok_or("The DOCX has no containing folder.")?;
        let root = Workspace::open(parent).map_err(|error| error.to_string())?;
        let relative = root
            .contained_regular(&path)
            .map_err(|error| error.to_string())?
            .ok_or("Choose a local DOCX file.")?;
        if !path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("docx"))
        {
            return Err("Choose a DOCX file.".into());
        }
        let mut current = state.lock().map_err(|error| error.to_string())?;
        if current.chat_scope != scope || current.active.is_none() {
            return Err("The workspace changed. Choose the DOCX again.".into());
        }
        current.next_docx_selection = current
            .next_docx_selection
            .checked_add(1)
            .ok_or("DOCX selection limit reached.")?;
        let key = format!("selected-docx-{}", current.next_docx_selection);
        current.docx_selection = Some(HostSelection {
            key: key.clone(),
            root,
            relative: relative.clone(),
        });
        Ok(Some(PickedDocx {
            source: key,
            label: relative,
        }))
    }

    #[tauri::command]
    fn discard_docx_selection(state: State<'_, Current>, source: String) -> Response<()> {
        let mut current = state.lock().map_err(|error| error.to_string())?;
        if current
            .docx_selection
            .as_ref()
            .is_some_and(|selection| selection.key == source)
        {
            current.docx_selection = None;
        }
        Ok(())
    }

    #[tauri::command]
    async fn import_docx(
        state: State<'_, Current>,
        source: String,
        parent: String,
        name: String,
    ) -> Response<offish::docx::Imported> {
        let control = ImportControl::new();
        let worker_control = control.clone();
        let (source_root, source_relative, destination_root, destination, index) = {
            let mut current = state.lock().map_err(|error| error.to_string())?;
            match &current.import_job {
                Some(ActiveImport::Docx(_)) => {
                    return Err("A DOCX import is already running.".into());
                }
                Some(ActiveImport::Pdf(_)) => {
                    return Err("A PDF import is already running.".into());
                }
                None => {}
            }
            let workspace = current.active.as_ref().ok_or("Open a workspace first.")?;
            let (index, destination_root, destination) = workspace
                .route(&parent)
                .map_err(|error| error.to_string())?;
            let (source_root, source_relative) = if source.starts_with("selected-docx-") {
                let selection = current
                    .docx_selection
                    .as_ref()
                    .filter(|selection| selection.key == source)
                    .ok_or("Choose the DOCX again.")?;
                (&selection.root, selection.relative.as_str())
            } else {
                let (_, root, relative) = workspace
                    .route(&source)
                    .map_err(|error| error.to_string())?;
                (root, relative)
            };
            let request = (
                source_root.try_clone().map_err(|error| error.to_string())?,
                source_relative.to_string(),
                destination_root
                    .try_clone()
                    .map_err(|error| error.to_string())?,
                destination.to_string(),
                index,
            );
            current.import_job = Some(ActiveImport::Docx(control));
            request
        };
        let outcome = tauri::async_runtime::spawn_blocking(move || {
            let mut imported = docx::import_docx_between(
                &source_root,
                &source_relative,
                &destination_root,
                &destination,
                &name,
                &worker_control,
            )
            .map_err(|error| error.to_string())?;
            imported.markdown_path = format!("root-{index}/{}", imported.markdown_path);
            imported.report_path = format!("root-{index}/{}", imported.report_path);
            Ok(imported)
        })
        .await;
        if let Ok(mut current) = state.lock() {
            current.import_job = None;
        }
        outcome.map_err(|error| error.to_string())?
    }

    #[tauri::command]
    fn cancel_docx_import(state: State<'_, Current>) -> Response<()> {
        let control = {
            let current = state.lock().map_err(|error| error.to_string())?;
            match &current.import_job {
                Some(ActiveImport::Docx(control)) => control.clone(),
                _ => return Err("No DOCX import is running.".into()),
            }
        };
        control.cancel().map_err(|error| error.to_string())
    }

    #[tauri::command]
    async fn choose_pdf(app: AppHandle, state: State<'_, Current>) -> Response<Option<PickedDocx>> {
        let (scope, initial_folder) = {
            let current = state.lock().map_err(|error| error.to_string())?;
            let active = current.active.as_ref().ok_or("Open a workspace first.")?;
            (
                current.chat_scope,
                active
                    .available_roots()
                    .next()
                    .map(|(_, root)| PathBuf::from(&root.name)),
            )
        };
        let Some(path) = pick_paths(&app, "Choose a PDF", false, false, initial_folder)
            .await?
            .and_then(|mut paths| paths.pop())
        else {
            return Ok(None);
        };
        let parent = path.parent().ok_or("The PDF has no containing folder.")?;
        let root = Workspace::open(parent).map_err(|error| error.to_string())?;
        let relative = root
            .contained_regular(&path)
            .map_err(|error| error.to_string())?
            .ok_or("Choose a local PDF file.")?;
        if !path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
        {
            return Err("Choose a PDF file.".into());
        }
        let mut current = state.lock().map_err(|error| error.to_string())?;
        if current.chat_scope != scope || current.active.is_none() {
            return Err("The workspace changed. Choose the PDF again.".into());
        }
        current.next_pdf_selection = current
            .next_pdf_selection
            .checked_add(1)
            .ok_or("PDF selection limit reached.")?;
        let key = format!("selected-pdf-{}", current.next_pdf_selection);
        current.pdf_selection = Some(HostSelection {
            key: key.clone(),
            root,
            relative: relative.clone(),
        });
        Ok(Some(PickedDocx {
            source: key,
            label: relative,
        }))
    }

    #[tauri::command]
    fn discard_pdf_selection(state: State<'_, Current>, source: String) -> Response<()> {
        let mut current = state.lock().map_err(|error| error.to_string())?;
        if current
            .pdf_selection
            .as_ref()
            .is_some_and(|selection| selection.key == source)
        {
            current.pdf_selection = None;
        }
        Ok(())
    }

    #[tauri::command]
    async fn import_pdf(
        state: State<'_, Current>,
        source: String,
        parent: String,
        name: String,
    ) -> Response<offish::pdf::Imported> {
        let control = ImportControl::labelled("PDF import");
        let worker_control = control.clone();
        let (source_root, source_relative, destination_root, destination, index) = {
            let mut current = state.lock().map_err(|error| error.to_string())?;
            match &current.import_job {
                Some(ActiveImport::Pdf(_)) => {
                    return Err("A PDF import is already running.".into());
                }
                Some(ActiveImport::Docx(_)) => {
                    return Err("A DOCX import is already running.".into());
                }
                None => {}
            }
            let workspace = current.active.as_ref().ok_or("Open a workspace first.")?;
            let (index, destination_root, destination) = workspace
                .route(&parent)
                .map_err(|error| error.to_string())?;
            let (source_root, source_relative) = if source.starts_with("selected-pdf-") {
                let selection = current
                    .pdf_selection
                    .as_ref()
                    .filter(|selection| selection.key == source)
                    .ok_or("Choose the PDF again.")?;
                (&selection.root, selection.relative.as_str())
            } else {
                let (_, root, relative) = workspace
                    .route(&source)
                    .map_err(|error| error.to_string())?;
                (root, relative)
            };
            let request = (
                source_root.try_clone().map_err(|error| error.to_string())?,
                source_relative.to_string(),
                destination_root
                    .try_clone()
                    .map_err(|error| error.to_string())?,
                destination.to_string(),
                index,
            );
            current.import_job = Some(ActiveImport::Pdf(control));
            request
        };
        let outcome = tauri::async_runtime::spawn_blocking(move || {
            let mut imported = pdf::import_pdf_between(
                &source_root,
                &source_relative,
                &destination_root,
                &destination,
                &name,
                &worker_control,
            )
            .map_err(|error| error.to_string())?;
            imported.markdown_path = format!("root-{index}/{}", imported.markdown_path);
            imported.report_path = format!("root-{index}/{}", imported.report_path);
            Ok(imported)
        })
        .await;
        if let Ok(mut current) = state.lock() {
            current.import_job = None;
        }
        outcome.map_err(|error| error.to_string())?
    }

    #[tauri::command]
    fn cancel_pdf_import(state: State<'_, Current>) -> Response<()> {
        let control = {
            let current = state.lock().map_err(|error| error.to_string())?;
            match &current.import_job {
                Some(ActiveImport::Pdf(control)) => control.clone(),
                _ => return Err("No PDF import is running.".into()),
            }
        };
        control.cancel().map_err(|error| error.to_string())
    }

    #[tauri::command]
    async fn copy_text(app: AppHandle, text: String) -> Response<()> {
        let (send, mut receive) = tauri::async_runtime::channel(1);
        #[cfg(windows)]
        let window = app
            .get_webview_window("main")
            .ok_or("Clipboard is unavailable.")?;
        app.run_on_main_thread(move || {
            #[cfg(target_os = "linux")]
            let result = {
                gtk::Clipboard::get(&gtk::gdk::SELECTION_CLIPBOARD).set_text(&text);
                Ok(())
            };
            #[cfg(windows)]
            let result = window
                .hwnd()
                .map_err(|error| error.to_string())
                .and_then(|owner| crate::windows_shell::set_clipboard(owner, &text));
            let _ = send.try_send(result);
        })
        .map_err(|error| error.to_string())?;
        receive
            .recv()
            .await
            .ok_or_else(|| String::from("Clipboard is unavailable."))?
    }

    #[tauri::command]
    async fn clipboard_text(app: AppHandle) -> Response<Option<String>> {
        let (send, mut receive) = tauri::async_runtime::channel(1);
        #[cfg(windows)]
        let window = app
            .get_webview_window("main")
            .ok_or("Clipboard is unavailable.")?;
        app.run_on_main_thread(move || {
            #[cfg(target_os = "linux")]
            gtk::Clipboard::get(&gtk::gdk::SELECTION_CLIPBOARD).request_text(move |_, text| {
                let _ = send.try_send(Ok(text.map(str::to_owned)));
            });
            #[cfg(windows)]
            let _ = send.try_send(
                window
                    .hwnd()
                    .map_err(|error| error.to_string())
                    .and_then(crate::windows_shell::clipboard_text),
            );
        })
        .map_err(|error| error.to_string())?;
        receive
            .recv()
            .await
            .ok_or_else(|| String::from("Clipboard is unavailable."))?
    }

    #[cfg(target_os = "linux")]
    fn write_linux_clipboard(
        text: &str,
        html: Option<&str>,
        offish: Option<&str>,
    ) -> Result<(), String> {
        use gtk::gdk::Atom;
        let clipboard = gtk::Clipboard::get(&gtk::gdk::SELECTION_CLIPBOARD);
        let text = text.to_string();
        let html = html.unwrap_or("").to_string();
        let offish = offish.unwrap_or("").to_string();
        let targets = [
            gtk::TargetEntry::new("UTF8_STRING", gtk::TargetFlags::empty(), 0),
            gtk::TargetEntry::new("text/plain", gtk::TargetFlags::empty(), 0),
            gtk::TargetEntry::new("text/html", gtk::TargetFlags::empty(), 1),
            gtk::TargetEntry::new("application/x-offish-sheet", gtk::TargetFlags::empty(), 2),
        ];
        clipboard.set_with_data(&targets, move |_, selection, info| match info {
            1 if !html.is_empty() => {
                selection.set(&Atom::intern("text/html"), 8, html.as_bytes());
            }
            2 if !offish.is_empty() => {
                selection.set(
                    &Atom::intern("application/x-offish-sheet"),
                    8,
                    offish.as_bytes(),
                );
            }
            _ => {
                selection.set_text(&text);
            }
        });
        Ok(())
    }

    #[cfg(target_os = "linux")]
    fn read_linux_clipboard(done: impl FnOnce(serde_json::Value) + 'static) {
        let clipboard = gtk::Clipboard::get(&gtk::gdk::SELECTION_CLIPBOARD);
        clipboard.request_contents(&gtk::gdk::Atom::intern("application/x-offish-sheet"), {
            let clipboard = clipboard.clone();
            move |_, offish| {
                let offish = String::from_utf8(offish.data().to_vec())
                    .ok()
                    .filter(|text| !text.is_empty());
                let html_clipboard = clipboard.clone();
                clipboard.request_contents(&gtk::gdk::Atom::intern("text/html"), move |_, html| {
                    let html = String::from_utf8(html.data().to_vec())
                        .ok()
                        .filter(|text| !text.is_empty());
                    html_clipboard.request_text(move |_, text| {
                        done(serde_json::json!({
                            "text": text.unwrap_or(""),
                            "html": html,
                            "offish": offish,
                        }));
                    });
                });
            }
        });
    }

    #[derive(serde::Serialize)]
    struct WorkspaceState {
        name: Option<String>,
        id: Option<u64>,
        saved: Vec<WorkspaceTile>,
        warning: Option<String>,
        startup_folder_notice: Option<Vec<PathBuf>>,
        export_available: bool,
        open_documents: Vec<String>,
        active_document: Option<String>,
        close_button: bool,
    }

    #[derive(serde::Serialize)]
    struct WorkspaceTile {
        id: u64,
        name: String,
        roots: Vec<PathBuf>,
    }

    #[tauri::command]
    fn workspace_state(state: State<'_, Current>) -> Response<WorkspaceState> {
        let current = state.lock().map_err(|error| error.to_string())?;
        let (saved, warning) = match current.catalog.load() {
            Ok(catalog) => (
                catalog
                    .saved
                    .into_iter()
                    .map(|entry| WorkspaceTile {
                        name: entry.name(),
                        id: entry.id,
                        roots: entry.roots,
                    })
                    .collect(),
                current.warning.clone(),
            ),
            Err(error) => (
                Vec::new(),
                Some(format!("Could not load saved workspaces: {error}")),
            ),
        };
        let (open_documents, active_document) = current
            .active
            .as_ref()
            .map(|active| {
                (
                    active.record.open_documents.clone(),
                    active.record.active_document.clone(),
                )
            })
            .unwrap_or_default();
        Ok(WorkspaceState {
            name: current.active.as_ref().map(|active| active.record.name()),
            id: current.active.as_ref().map(|active| active.record.id),
            saved,
            warning,
            startup_folder_notice: current
                .folder_change
                .as_ref()
                .map(|change| change.roots.clone()),
            export_available: cfg!(target_os = "linux"),
            open_documents,
            active_document,
            close_button: cfg!(target_os = "linux"),
        })
    }

    #[tauri::command]
    fn remember_open_documents(
        state: State<'_, Current>,
        paths: Vec<String>,
        active: Option<String>,
    ) -> Response<()> {
        let mut current = state.lock().map_err(|error| error.to_string())?;
        let snapshot = current
            .active
            .as_ref()
            .ok_or("Open a workspace first.")?
            .record
            .clone();
        let record = current
            .catalog
            .update(|catalog| catalog.set_open_documents(&snapshot, paths, active))
            .map_err(|error| error.to_string())?;
        if let Some(workspace) = current.active.as_mut() {
            if workspace.record.id == record.id {
                workspace.record = record;
            }
        }
        Ok(())
    }

    #[tauri::command]
    fn open_containing_folder(state: State<'_, Current>, path: String) -> Response<()> {
        let folder = with_workspace(state, |workspace| {
            let (_, root, relative) = workspace.route(&path)?;
            root.containing_folder(relative)
        })?;
        #[cfg(target_os = "linux")]
        let opener = "xdg-open";
        #[cfg(windows)]
        let opener = "explorer.exe";
        let mut child = std::process::Command::new(opener)
            .arg(folder)
            .spawn()
            .map_err(|error| format!("Cannot open the containing folder. {error}"))?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }

    #[tauri::command]
    fn open_markdown_url(destination: String) -> Response<()> {
        let url = url::Url::parse(&destination).map_err(|error| error.to_string())?;
        if !matches!(url.scheme(), "http" | "https" | "mailto")
            || destination.chars().any(char::is_control)
        {
            return Err("Only HTTP, HTTPS and mail links can open externally.".into());
        }
        #[cfg(windows)]
        return offish::platform::windows::secret::open_system_url(url.as_str())
            .map_err(|error| error.to_string());
        #[cfg(target_os = "linux")]
        {
            let mut child = std::process::Command::new("/usr/bin/xdg-open")
                .arg(url.as_str())
                .spawn()
                .map_err(|error| format!("Cannot open the link. {error}"))?;
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            Ok(())
        }
    }

    #[tauri::command]
    fn list_directory(state: State<'_, Current>, path: String) -> Response<Vec<Entry>> {
        with_workspace(state, |workspace| {
            if path.is_empty() {
                return Ok(workspace.root_entries());
            }
            let (_, root, relative) = workspace.route(&path)?;
            root.list(relative)
        })
    }

    #[tauri::command]
    async fn search_workspace(
        state: State<'_, Current>,
        query: String,
        rebuild: bool,
    ) -> Response<SearchReport> {
        let (index, roots, private_paths) = {
            let current = state.lock().map_err(|error| error.to_string())?;
            let active = current.active.as_ref().ok_or("Open a workspace first.")?;
            let roots = active
                .available_roots()
                .map(|(index, root)| SearchRoot::new(index, root))
                .collect::<io::Result<Vec<_>>>()
                .map_err(|error| error.to_string())?;
            (
                Arc::clone(&current.search),
                roots,
                current.private_paths.clone(),
            )
        };
        tauri::async_runtime::spawn_blocking(move || {
            let mut index = index.try_lock().map_err(|_| "Workspace search is busy.")?;
            index
                .search(&roots, &private_paths, &query, rebuild)
                .map_err(|error| error.to_string())
        })
        .await
        .map_err(|error| error.to_string())?
    }

    #[tauri::command]
    async fn find_workspace_names(
        state: State<'_, Current>,
        query: String,
        files_only: Option<bool>,
    ) -> Response<Vec<NameHit>> {
        let (roots, private_paths) = {
            let current = state.lock().map_err(|error| error.to_string())?;
            let workspace = current
                .active
                .as_ref()
                .ok_or("Open a workspace folder first.")?;
            let roots = workspace
                .available_roots()
                .map(|(index, root)| {
                    let label = root
                        .name
                        .rsplit('/')
                        .next()
                        .unwrap_or("workspace")
                        .to_owned();
                    Ok((SearchRoot::new(index, root)?, label))
                })
                .collect::<io::Result<Vec<_>>>()
                .map_err(|error| error.to_string())?;
            (roots, current.private_paths.clone())
        };
        tauri::async_runtime::spawn_blocking(move || {
            offish::workspace::search::find_names(
                &roots,
                &private_paths,
                &query,
                files_only.unwrap_or(false),
            )
            .map_err(|error| error.to_string())
        })
        .await
        .map_err(|error| error.to_string())?
    }

    #[tauri::command]
    fn create_entry(
        state: State<'_, Current>,
        parent: String,
        name: String,
        folder: bool,
    ) -> Response<Option<String>> {
        with_root(state, &parent, |root, relative| {
            root.create_entry(relative, &name, folder)
        })
    }

    #[tauri::command]
    fn rename_entry(
        state: State<'_, Current>,
        path: String,
        name: String,
    ) -> Response<Option<String>> {
        with_root(state, &path, |root, relative| {
            root.rename_entry(relative, &name)
        })
    }

    #[tauri::command]
    fn move_entry(
        state: State<'_, Current>,
        path: String,
        folder: String,
    ) -> Response<Option<String>> {
        with_workspace(state, |workspace| {
            let (source, root, path) = workspace.route(&path)?;
            let (destination, _, folder) = workspace.route(&folder)?;
            if source != destination {
                return Err(io::Error::other(
                    "Choose a destination within the same root folder.",
                ));
            }
            root.move_entry(path, folder)
        })
    }

    #[tauri::command]
    fn duplicate_entry(
        state: State<'_, Current>,
        path: String,
        name: String,
    ) -> Response<Option<String>> {
        with_root(state, &path, |root, relative| {
            root.duplicate_entry(relative, &name)
        })
    }

    #[tauri::command]
    fn trash_entry(state: State<'_, Current>, path: String) -> Response<Option<String>> {
        with_root(state, &path, |root, relative| root.trash_entry(relative))
    }

    #[tauri::command]
    fn delete_entry(state: State<'_, Current>, path: String) -> Response<Option<String>> {
        with_root(state, &path, |root, relative| root.delete_entry(relative))
    }

    #[tauri::command]
    fn list_trash(state: State<'_, Current>) -> Response<Vec<TrashEntry>> {
        with_workspace(state, |workspace| {
            let mut entries = Vec::new();
            for (index, root) in workspace.available_roots() {
                entries.extend(root.list_trash()?.into_iter().map(|mut entry| {
                    entry.id = format!("root-{index}/{}", entry.id);
                    entry.path = format!("root-{index}/{}", entry.path);
                    entry
                }));
            }
            Ok(entries)
        })
    }

    #[tauri::command]
    async fn empty_trash(app: AppHandle) -> Response<()> {
        tauri::async_runtime::spawn_blocking(move || {
            with_workspace(app.state(), ActiveWorkspace::empty_trash)
        })
        .await
        .map_err(|_| "Could not finish emptying Trash.")?
    }

    #[tauri::command]
    fn restore_entry(state: State<'_, Current>, id: String) -> Response<Option<String>> {
        with_root(state, &id, Workspace::restore_entry)
    }

    #[tauri::command]
    fn read_document(state: State<'_, Current>, path: String) -> Response<Document> {
        with_root(state, &path, |root, relative| root.read(relative))
    }

    #[tauri::command]
    async fn git_file_details(app: AppHandle, path: String) -> Response<GitFileDetails> {
        tauri::async_runtime::spawn_blocking(move || {
            with_root(app.state(), &path, Workspace::git_file_details)
        })
        .await
        .map_err(|_| "Could not read Git file details.")?
    }

    #[tauri::command]
    async fn git_commit_saved_file(
        app: AppHandle,
        path: String,
        branch_ref: String,
        expected_head: String,
        expected_revision: String,
        message: String,
    ) -> Response<GitCommitOutcome> {
        tauri::async_runtime::spawn_blocking(move || {
            let state = app.state::<Current>();
            let current = state.lock().map_err(|error| error.to_string())?;
            let workspace = current
                .active
                .as_ref()
                .ok_or("Open a workspace folder first.")?;
            let (_, root, relative) = workspace.route(&path).map_err(|error| error.to_string())?;
            let excluded = current.private_paths.clone();
            root.commit_saved_file(
                relative,
                &branch_ref,
                &expected_head,
                &expected_revision,
                &message,
                &excluded,
            )
            .map(GitCommitOutcome::from)
            .map_err(|error| error.to_string())
        })
        .await
        .map_err(|_| "Could not finish the Git commit.")?
    }

    fn sheet_links(
        app: &AppHandle,
        path: Option<&str>,
        source: &str,
    ) -> io::Result<(
        Vec<offish_sheet::LinkedSheet>,
        Vec<offish::sheet::LinkStamp>,
    )> {
        let Some(path) = path else {
            return Ok((Vec::new(), Vec::new()));
        };
        if !source.contains('!') {
            return Ok((Vec::new(), Vec::new()));
        }
        let root = with_root(app.state(), path, |root, _relative| root.try_clone())
            .map_err(io::Error::other)?;
        offish::sheet::load_link_graph(source, |link| {
            Ok(root
                .read(link)
                .ok()
                .and_then(|document| document.text.map(|text| (text, document.revision))))
        })
    }

    #[tauri::command]
    async fn sheet_review(
        app: AppHandle,
        source: String,
        candidate: String,
        path: Option<String>,
    ) -> Response<offish::sheet::Review> {
        tauri::async_runtime::spawn_blocking(move || -> std::io::Result<offish::sheet::Review> {
            let (links, stamps) = if let Some(path) = path.as_deref() {
                with_root(app.state(), path, |root, _relative| {
                    offish::sheet::load_link_graph_snapshot(&[&source, &candidate], |link| {
                        match root.read(link) {
                            Ok(document) => Ok(document.text.map(|text| (text, document.revision))),
                            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
                            Err(_) => Ok(None),
                        }
                    })
                })
                .map_err(io::Error::other)?
            } else {
                (Vec::new(), Vec::new())
            };
            let mut review = offish::sheet::review_linked(&source, &candidate, &links)?;
            review.dependencies = stamps;
            Ok(review)
        })
        .await
        .map_err(|_| "Spreadsheet review failed.")?
        .map_err(|error| error.to_string())
    }

    #[tauri::command]
    async fn sheet_view(
        app: AppHandle,
        source: String,
        edit: Option<offish::sheet::GridEdit>,
        operation: Option<serde_json::Value>,
        path: Option<String>,
    ) -> Response<offish::sheet::View> {
        tauri::async_runtime::spawn_blocking(move || -> std::io::Result<offish::sheet::View> {
            let identity = path.as_ref().and_then(|value| {
                value
                    .split_once('/')
                    .map(|(_, relative)| relative.to_string())
            });
            let (links, stamps) = sheet_links(&app, path.as_deref(), &source)?;
            let view = offish::sheet::inspect_linked_at(
                source,
                edit,
                operation,
                &links,
                identity.clone(),
            )?;
            offish::sheet::complete_sheet_view(view, stamps, |candidate| {
                let (next_links, next_stamps) = sheet_links(&app, path.as_deref(), candidate)?;
                let refreshed = offish::sheet::inspect_linked_at(
                    candidate.to_string(),
                    None,
                    None,
                    &next_links,
                    identity.clone(),
                )?;
                Ok((refreshed, next_stamps))
            })
        })
        .await
        .map_err(|_| "Spreadsheet calculation failed.")?
        .map_err(|error| error.to_string())
    }

    #[tauri::command]
    async fn sheet_clipboard_write(
        app: AppHandle,
        text: String,
        html: Option<String>,
        offish: Option<String>,
    ) -> Response<()> {
        let (send, mut receive) = tauri::async_runtime::channel(1);
        #[cfg(windows)]
        let window = app
            .get_webview_window("main")
            .ok_or("Clipboard is unavailable.")?;
        app.run_on_main_thread(move || {
            #[cfg(target_os = "linux")]
            let result = write_linux_clipboard(&text, html.as_deref(), offish.as_deref());
            #[cfg(windows)]
            let result = window
                .hwnd()
                .map_err(|error| error.to_string())
                .and_then(|owner| {
                    crate::windows_shell::set_clipboard_rich(
                        owner,
                        &text,
                        html.as_deref(),
                        offish.as_deref(),
                    )
                });
            let _ = send.try_send(result);
        })
        .map_err(|error| error.to_string())?;
        receive
            .recv()
            .await
            .ok_or_else(|| String::from("Clipboard is unavailable."))?
    }

    #[tauri::command]
    async fn sheet_clipboard_read(app: AppHandle) -> Response<serde_json::Value> {
        let (send, mut receive) = tauri::async_runtime::channel(1);
        #[cfg(windows)]
        let window = app
            .get_webview_window("main")
            .ok_or("Clipboard is unavailable.")?;
        app.run_on_main_thread(move || {
            #[cfg(target_os = "linux")]
            read_linux_clipboard(move |payload| {
                let _ = send.try_send(Ok(payload));
            });
            #[cfg(windows)]
            {
                let payload = window
                    .hwnd()
                    .map_err(|error| error.to_string())
                    .and_then(crate::windows_shell::clipboard_rich)
                    .unwrap_or((None, None, None));
                let _ = send.try_send(Ok(serde_json::json!({
                    "text": payload.0.unwrap_or_default(),
                    "html": payload.1,
                    "offish": payload.2,
                })));
            }
        })
        .map_err(|error| error.to_string())?;
        receive
            .recv()
            .await
            .ok_or_else(|| String::from("Clipboard is unavailable."))?
    }

    #[tauri::command]
    fn publish_sheet_upgrade(
        state: State<'_, Current>,
        path: String,
        base: String,
        text: String,
    ) -> Response<Save> {
        with_root(state, &path, |root, relative| {
            root.publish_sheet_upgrade(relative, &base, &text)
        })
    }

    #[tauri::command]
    async fn sheet_stamps(
        app: AppHandle,
        path: String,
        source: String,
    ) -> Response<Vec<offish::sheet::LinkStamp>> {
        tauri::async_runtime::spawn_blocking(move || {
            sheet_links(&app, Some(&path), &source).map(|(_, stamps)| stamps)
        })
        .await
        .map_err(|_| "Could not check linked spreadsheets.")?
        .map_err(|error| error.to_string())
    }

    #[tauri::command]
    fn sheet_formula(formula: String) -> Response<serde_json::Value> {
        let scan = offish_sheet::scan_formula_tolerant(&formula);
        Ok(serde_json::json!({
            "refs": scan.refs.iter().map(|item| match item {
                offish_sheet::RefTarget::Cell(cell) => serde_json::json!({
                    "kind": "cell",
                    "text": cell.a1(),
                    "start": cell.start,
                    "end": cell.end,
                    "file": cell.file,
                    "column": cell.column,
                    "row": cell.row,
                }),
                offish_sheet::RefTarget::Range { start, end, span_start, span_end } => serde_json::json!({
                    "kind": "range",
                    "start": start.a1(),
                    "end": end.a1(),
                    "span_start": span_start,
                    "span_end": span_end,
                    "file": start.file,
                    "left": start.column.min(end.column),
                    "top": start.row.min(end.row),
                    "right": start.column.max(end.column),
                    "bottom": start.row.max(end.row),
                }),
                offish_sheet::RefTarget::Name { name, start, end } => serde_json::json!({
                    "kind": "name",
                    "name": name,
                    "start": start,
                    "end": end,
                }),
                offish_sheet::RefTarget::LinkedName { file, name, qualifier, end } => serde_json::json!({
                    "kind": "linkedName", "file": file, "name": name, "start": qualifier, "end": end,
                }),
            }).collect::<Vec<_>>(),
            "files": scan.files,
            "names": scan.names,
        }))
    }

    #[tauri::command]
    async fn sheet_link_names(
        app: AppHandle,
        workspace_id: String,
        path: String,
        formula: String,
    ) -> Response<Vec<offish::sheet::LinkNameOffer>> {
        tauri::async_runtime::spawn_blocking(move || {
            with_workspace(app.state(), |workspace| {
                if workspace.record.id.to_string() != workspace_id {
                    return Err(io::Error::other("The workspace changed."));
                }
                let (_, root, origin) = workspace.route(&path)?;
                Ok(offish::sheet::link_name_offers(root, origin, &formula))
            })
        })
        .await
        .map_err(|error| error.to_string())?
    }

    #[tauri::command]
    async fn name_sheet_link(
        app: AppHandle,
        workspace_id: String,
        path: String,
        formula: String,
        choice: offish::sheet::LinkNameChoice,
    ) -> Response<String> {
        tauri::async_runtime::spawn_blocking(move || {
            with_workspace(app.state(), |workspace| {
                if workspace.record.id.to_string() != workspace_id {
                    return Err(io::Error::other("The workspace changed."));
                }
                let (_, root, origin) = workspace.route(&path)?;
                offish::sheet::name_linked_cell(root, origin, &formula, choice)
            })
        })
        .await
        .map_err(|error| error.to_string())?
    }

    #[tauri::command]
    fn save_document(
        state: State<'_, Current>,
        path: String,
        base: String,
        text: String,
    ) -> Response<Save> {
        with_root(state, &path, |root, relative| {
            root.save(relative, &base, &text)
        })
    }

    #[tauri::command]
    fn save_source_edits(
        state: State<'_, Current>,
        path: String,
        base: String,
        batch: SourceEdits,
    ) -> Response<Save> {
        with_root(state, &path, |root, relative| {
            root.save_source_edits(relative, &base, &batch)
        })
    }

    #[tauri::command]
    fn inspect_pdf_derivative(
        state: State<'_, Current>,
        path: String,
    ) -> Response<offish::pdf::DerivativeInspection> {
        let current = state
            .lock()
            .map_err(|_| "Workspace state is unavailable.")?;
        let workspace = current.active.as_ref().ok_or("Open a workspace first.")?;
        Ok(pdf::inspect_derivative(
            workspace,
            &current.private_paths,
            &path,
        ))
    }

    #[tauri::command]
    async fn render_pdf_page_preview(
        state: State<'_, Current>,
        path: String,
        base: Option<String>,
        page: u32,
    ) -> Response<offish::pdf::RenderedPageImage> {
        let resolved = {
            let current = state
                .lock()
                .map_err(|_| "Workspace state is unavailable.")?;
            let workspace = current.active.as_ref().ok_or("Open a workspace first.")?;
            pdf::resolve_pdf_page(
                workspace,
                &current.private_paths,
                &path,
                base.as_deref(),
                page,
            )
            .map_err(|error| error.to_string())?
        };
        let control = ImportControl::labelled("PDF page preview");
        tauri::async_runtime::spawn_blocking(move || {
            let rendered = pdf::render_pdf_page_isolated(
                &resolved.pdf_bytes,
                resolved.reference.page,
                resolved.report_page_count,
                pdf::MAX_PAGE_IMAGE_BYTES,
                &control,
            )
            .map_err(|error| error.to_string())?;
            Ok(pdf::RenderedPageImage {
                mime: "image/png".into(),
                bytes: rendered.bytes,
                width: rendered.width,
                height: rendered.height,
                page: resolved.reference.page,
                source_path: resolved.reference.source_path,
                source_label: resolved.reference.source_label,
                source_sha256: resolved.reference.source_sha256,
                base_revision: resolved.base_revision,
            })
        })
        .await
        .map_err(|error| format!("The PDF page preview worker failed: {error}"))?
    }

    #[tauri::command]
    async fn read_pdf_review_page(
        state: State<'_, Current>,
        chat_id: u32,
        operation_id: String,
        path: String,
        base_revision: String,
    ) -> Response<offish::pdf::RenderedPageImage> {
        let (reference, cached, pdf_bytes, page_count) = {
            let current = state
                .lock()
                .map_err(|_| "Workspace state is unavailable.")?;
            let workspace = current.active.as_ref().ok_or("Open a workspace first.")?;
            let Some((recorded_path, recorded_base, reference, cached)) = current
                .conversations
                .get(&chat_id)
                .and_then(|conversation| conversation.staged_pdf_review(&operation_id))
            else {
                return Err(
                    "The PDF review evidence has expired or does not belong to this chat.".into(),
                );
            };
            if recorded_path != path || recorded_base != base_revision {
                return Err(
                    "The PDF review evidence does not match this document or revision.".into(),
                );
            }
            let resolved = pdf::resolve_pdf_page(
                workspace,
                &current.private_paths,
                &path,
                Some(&base_revision),
                reference.page,
            )
            .map_err(|error| error.to_string())?;
            if resolved.reference != reference {
                return Err(
                    "The preserved PDF source or page boundaries changed since this correction was prepared."
                        .into(),
                );
            }
            (
                reference,
                cached,
                resolved.pdf_bytes,
                resolved.report_page_count,
            )
        };
        if let Some(image) = cached {
            return Ok(pdf::RenderedPageImage {
                mime: "image/png".into(),
                bytes: image.bytes,
                width: image.width,
                height: image.height,
                page: reference.page,
                source_path: reference.source_path,
                source_label: reference.source_label,
                source_sha256: reference.source_sha256,
                base_revision,
            });
        }
        let control = ImportControl::labelled("PDF review page");
        tauri::async_runtime::spawn_blocking(move || {
            let rendered = pdf::render_pdf_page_isolated(
                &pdf_bytes,
                reference.page,
                page_count,
                pdf::MAX_PAGE_IMAGE_BYTES,
                &control,
            )
            .map_err(|error| error.to_string())?;
            Ok(pdf::RenderedPageImage {
                mime: "image/png".into(),
                bytes: rendered.bytes,
                width: rendered.width,
                height: rendered.height,
                page: reference.page,
                source_path: reference.source_path,
                source_label: reference.source_label,
                source_sha256: reference.source_sha256,
                base_revision,
            })
        })
        .await
        .map_err(|error| format!("The PDF review render worker failed: {error}"))?
    }

    #[tauri::command]
    fn pending_ai_edit(
        state: State<'_, Current>,
        path: String,
    ) -> Response<Option<offish::workspace::review::persisted::PendingEdit>> {
        with_root(state, &path, |root, relative| {
            root.pending_ai_edit(relative)
        })
    }

    #[tauri::command]
    fn stage_ai_edit(
        state: State<'_, Current>,
        path: String,
        proposal: Proposal,
        chat_id: u32,
        date: String,
    ) -> Response<Save> {
        let current = state
            .lock()
            .map_err(|_| "Workspace state is unavailable.")?;
        let workspace = current.active.as_ref().ok_or("Open a workspace first.")?;
        let (_, root, relative) = workspace.route(&path).map_err(|error| error.to_string())?;
        let history = HistoryStore::new(&current.chat, workspace)
            .map_err(|error| error.to_string())?
            .for_chat(chat_id);
        if !history
            .load()
            .map_err(|error| error.to_string())?
            .iter()
            .any(|message| message.id == proposal.operation_id)
        {
            return Err("The review does not belong to this chat.".into());
        }
        if proposal.operation_id.starts_with("ws-") {
            current
                .conversations
                .get(&chat_id)
                .ok_or("The private review has expired.")?
                .verify_workspace_review(
                    workspace,
                    &proposal.operation_id,
                    Some((&path, &proposal)),
                )
                .map_err(|error| error.to_string())?;
        }
        root.stage_ai_edit(relative, &proposal, chat_id, date)
            .map_err(|error| error.to_string())
    }

    #[tauri::command]
    fn decide_ai_edit(
        state: State<'_, Current>,
        path: String,
        base: String,
        selected: Vec<String>,
        accept: bool,
        dependencies: Option<Vec<offish::sheet::LinkStamp>>,
    ) -> Response<offish::workspace::review::persisted::Decision> {
        let current = state
            .lock()
            .map_err(|_| "Workspace state is unavailable.")?;
        let workspace = current.active.as_ref().ok_or("Open a workspace first.")?;
        let (_, root, relative) = workspace.route(&path).map_err(|error| error.to_string())?;
        let result = root
            .decide_ai_edit(relative, &base, &selected, accept, dependencies.as_deref())
            .map_err(|error| error.to_string())?;
        if !result.conflict
            && let Ok(history) = HistoryStore::new(&current.chat, workspace)
            && let history = history.for_chat(result.chat_id)
            && let Ok(messages) = history.load()
            && messages
                .iter()
                .any(|message| message.id == result.operation_id)
        {
            let _ = offish::agent::record_review_decision(
                &history,
                &result.operation_id,
                &result.disk.revision,
                if accept { "accepted" } else { "rejected" },
                &selected,
                &path,
            );
        }
        Ok(result)
    }

    #[tauri::command]
    fn accept_review_hunk(
        state: State<'_, Current>,
        path: String,
        proposal: Proposal,
        hunk_id: String,
        chat_id: Option<u32>,
        fixture_chat: Option<u32>,
        dependencies: Option<Vec<offish::sheet::LinkStamp>>,
    ) -> Response<Acceptance> {
        let mut current = state
            .lock()
            .map_err(|_| "Workspace state is unavailable.")?;
        let workspace = current.active.as_ref().ok_or("Open a workspace first.")?;
        let (_, root, relative) = workspace.route(&path).map_err(|error| error.to_string())?;
        if offish::agent::native_fixture_enabled() {
            let history = HistoryStore::new(&current.chat, workspace)
                .map_err(|error| error.to_string())?
                .for_chat(fixture_chat.unwrap_or(0));
            let result = offish::agent::resolve_fixture_review_with_dependencies(
                workspace,
                &history,
                &path,
                &proposal,
                Some(hunk_id.clone()),
                dependencies.as_deref(),
            )
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "No fixture edit was applied.".to_owned())?;
            let (revision, state) = match &result {
                Acceptance::Accepted { revision, .. } => (revision.clone(), "accepted"),
                Acceptance::Conflict { .. } => (proposal.base_revision.clone(), "conflict"),
            };
            offish::agent::record_review_decision(
                &history,
                &proposal.operation_id,
                &revision,
                state,
                std::slice::from_ref(&hunk_id),
                &path,
            )
            .map_err(|error| error.to_string())?;
            return Ok(result);
        }
        let chat_id = chat_id.ok_or("The review does not belong to a chat.")?;
        let history = HistoryStore::new(&current.chat, workspace)
            .map_err(|error| error.to_string())?
            .for_chat(chat_id);
        if !history
            .load()
            .map_err(|error| error.to_string())?
            .iter()
            .any(|message| message.id == proposal.operation_id)
        {
            return Err("The review does not belong to this chat.".into());
        }
        if proposal.path != relative {
            return Err("The proposal targets another document.".into());
        }
        if proposal.operation_id.starts_with("ws-") {
            current
                .conversations
                .get(&chat_id)
                .ok_or("The private review has expired.")?
                .verify_workspace_review(
                    workspace,
                    &proposal.operation_id,
                    Some((&path, &proposal)),
                )
                .map_err(|error| error.to_string())?;
        }
        let pdf_checked = if let Some(conversation) = current.conversations.get(&chat_id) {
            conversation
                .verify_pdf_acceptance(workspace, &current.private_paths, &path, &proposal)
                .map_err(|error| error.to_string())?
        } else if proposal.source_reference.is_some() {
            return Err(
                "PDF correction provenance has expired or was not issued by this chat. Request a new correction."
                    .into(),
            );
        } else {
            None
        };
        let result = offish::agent::accept_chat_hunk_with_dependencies(
            &history,
            root,
            &proposal,
            &hunk_id,
            &path,
            dependencies.as_deref(),
        )
        .map_err(|error| error.to_string())?;
        if matches!(&result, Acceptance::Accepted { .. })
            && let Some(conversation) = current.conversations.get_mut(&chat_id)
        {
            conversation.clear_workspace_review(&proposal.operation_id);
        }
        if pdf_checked.is_some()
            && let Some(conversation) = current.conversations.get_mut(&chat_id)
        {
            conversation.clear_pdf_review(&proposal.operation_id);
        }
        Ok(result)
    }

    #[tauri::command]
    fn note_review_decision(
        state: State<'_, Current>,
        chat_id: u32,
        id: String,
        revision: String,
        state_name: String,
        hunk_ids: Option<Vec<String>>,
    ) -> Response<()> {
        if !matches!(state_name.as_str(), "accepted" | "rejected" | "conflict") {
            return Err("The review decision is not valid.".into());
        }
        let mut current = state
            .lock()
            .map_err(|_| "Workspace state is unavailable.")?;
        let workspace = current.active.as_ref().ok_or("Open a workspace first.")?;
        let history = HistoryStore::new(&current.chat, workspace)
            .map_err(|error| error.to_string())?
            .for_chat(chat_id);
        offish::agent::note_review_decision(
            &history,
            &id,
            &revision,
            &state_name,
            hunk_ids.as_deref().unwrap_or(&[]),
            "",
        )
        .map_err(|error| error.to_string())?;
        if let Some(conversation) = current.conversations.get_mut(&chat_id) {
            conversation.clear_pdf_review(&id);
            conversation.clear_workspace_review(&id);
        }
        Ok(())
    }

    #[tauri::command]
    async fn rollback_provider_sessions(app: AppHandle, scope: u64) -> Response<()> {
        tauri::async_runtime::spawn_blocking(move || {
            let state = app.state::<Current>();
            // Drains and the rollback guard outlive the app mutex. A later
            // tombstone or removal failure must still wait for workers that
            // already started, and only then release their leases.
            let mut drains = Vec::new();
            let mut guard = None;
            let setup = (|| {
                let mut current = state
                    .lock()
                    .map_err(|_| "Conversation state is unavailable.")?;
                if current.rolling_back == Some(scope) {
                    return Err("Provider sessions are being rolled back.".into());
                }
                let workspace = chat_workspace(&current, scope)?;
                let workspace_id = workspace.record.id;
                let history = HistoryStore::new(&current.chat, workspace)
                    .map_err(|error| error.to_string())?;
                guard = Some(
                    history
                        .begin_rollback()
                        .map_err(|error| error.to_string())?,
                );
                current.rolling_back = Some(scope);
                let root = history.directory().to_owned();
                let generations = history
                    .chat_generations()
                    .map_err(|error| error.to_string())?;
                for (chat, generation) in generations {
                    let place = offish::agent::cursor::Place {
                        root: root.clone(),
                        workspace: workspace_id,
                        chat,
                        generation,
                    };
                    match offish::agent::CursorDrain::start(
                        current.conversations.get_mut(&chat),
                        place,
                    ) {
                        Ok(drain) => drains.push(drain),
                        Err(error) => return Err(error.to_string()),
                    }
                }
                Ok(())
            })();
            let finished = setup.and_then(|()| {
                let mut pending = std::mem::take(&mut drains);
                for drain in pending.drain(..) {
                    offish::agent::CursorDrain::finish(drain).map_err(|error| error.to_string())?;
                }
                let guard = guard
                    .as_ref()
                    .ok_or("Provider sessions are being rolled back.")?;
                let current = state
                    .lock()
                    .map_err(|_| "Conversation state is unavailable.")?;
                let workspace = chat_workspace(&current, scope)?;
                let history = HistoryStore::new(&current.chat, workspace)
                    .map_err(|error| error.to_string())?;
                offish::agent::complete_provider_rollback(workspace, &history, guard)
                    .map_err(|error| error.to_string())
            });
            drop(drains);
            if let Ok(mut current) = state.lock() {
                if current.rolling_back == Some(scope) {
                    current.rolling_back = None;
                }
            }
            drop(guard);
            finished
        })
        .await
        .map_err(|_| "Could not roll provider sessions back.")?
    }

    #[tauri::command]
    fn reject_fixture_review(
        state: State<'_, Current>,
        path: String,
        proposal: Proposal,
        fixture_chat: u32,
    ) -> Response<()> {
        if !offish::agent::native_fixture_enabled() {
            return Ok(());
        }
        let current = state
            .lock()
            .map_err(|_| "Workspace state is unavailable.")?;
        let workspace = current.active.as_ref().ok_or("Open a workspace first.")?;
        let history = HistoryStore::new(&current.chat, workspace)
            .map_err(|error| error.to_string())?
            .for_chat(fixture_chat);
        offish::agent::resolve_fixture_review(workspace, &history, &path, &proposal, None)
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    #[tauri::command]
    fn review_history(state: State<'_, Current>, path: String) -> Response<ReviewHistory> {
        with_root(state, &path, Workspace::review_history)
    }

    #[tauri::command]
    fn restore_review_checkpoint(
        state: State<'_, Current>,
        path: String,
        base: String,
        id: u64,
    ) -> Response<(Save, Option<String>)> {
        with_root(state, &path, |root, relative| {
            root.restore_checkpoint_with_text(relative, &base, id)
        })
    }

    #[tauri::command]
    fn delete_review_checkpoint(state: State<'_, Current>, path: String, id: u64) -> Response<()> {
        with_root(state, &path, |root, relative| {
            root.delete_checkpoint(relative, id)
        })
    }

    #[tauri::command]
    fn review_preimage(state: State<'_, Current>, path: String, id: u64) -> Response<String> {
        with_root(state, &path, |root, relative| {
            root.review_preimage(relative, id)
        })
    }

    #[tauri::command]
    fn keep_disk_after_review_conflict(
        state: State<'_, Current>,
        path: String,
        id: u64,
        base: String,
    ) -> Response<()> {
        with_root(state, &path, |root, relative| {
            root.keep_disk_after_review_conflict(relative, id, Some(&base))
        })
    }

    #[tauri::command]
    async fn inspect_table_cell(source: String, address: TableCellAddress) -> Response<TableCell> {
        tauri::async_runtime::spawn_blocking(move || table_cell::inspect(&source, &address))
            .await
            .map_err(|error| error.to_string())?
            .map_err(|error| error.to_string())
    }

    #[tauri::command]
    async fn edit_table_cell(
        source: String,
        address: TableCellAddress,
        replacement: String,
    ) -> Response<TableCell> {
        tauri::async_runtime::spawn_blocking(move || {
            table_cell::edit(&source, &address, &replacement)
        })
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())
    }

    #[tauri::command]
    async fn read_preview_image(
        app: AppHandle,
        path: String,
        reference: String,
    ) -> Response<PreviewImage> {
        tauri::async_runtime::spawn_blocking(move || {
            with_root(app.state(), &path, |root, document| {
                root.read_preview_image(document, &reference)
            })
        })
        .await
        .map_err(|error| error.to_string())?
    }

    #[tauri::command]
    async fn store_markdown_image(
        app: AppHandle,
        workspace_id: String,
        path: String,
        encoded: String,
    ) -> Response<(String, Option<String>)> {
        use base64::Engine;

        tauri::async_runtime::spawn_blocking(move || {
            if encoded.len() > (4 * 1024 * 1024_usize).div_ceil(3) * 4 {
                return Err("The clipboard image exceeds 4 MiB.".into());
            }
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(encoded)
                .map_err(|error| error.to_string())?;
            with_workspace(app.state(), |workspace| {
                if workspace.record.id.to_string() != workspace_id {
                    return Err(io::Error::other("The active workspace changed."));
                }
                let (_, root, document) = workspace.route(&path)?;
                root.store_markdown_image(document, &bytes)
            })
        })
        .await
        .map_err(|error| error.to_string())?
    }

    #[tauri::command]
    async fn read_standalone_image(app: AppHandle, path: String) -> Response<PreviewImage> {
        tauri::async_runtime::spawn_blocking(move || {
            with_root(app.state(), &path, |root, relative| {
                root.read_standalone_image(relative)
            })
        })
        .await
        .map_err(|error| error.to_string())?
    }

    #[tauri::command]
    fn recovery_draft(state: State<'_, Current>, path: String) -> Response<Option<String>> {
        with_root(state, &path, |root, relative| root.recovery_draft(relative))
    }

    #[tauri::command]
    fn discard_recovery(state: State<'_, Current>, path: String, draft: String) -> Response<()> {
        with_root(state, &path, |root, relative| {
            root.discard_recovery(relative, &draft)
        })
    }

    #[tauri::command]
    fn close_offish(window: WebviewWindow) -> Response<()> {
        window.destroy().map_err(|error| error.to_string())
    }

    #[cfg(target_os = "linux")]
    fn tab_cycle_direction(key: gdk::keys::Key, modifiers: gdk::ModifierType) -> Option<bool> {
        use gdk::{
            ModifierType as Modifiers,
            keys::constants::{ISO_Left_Tab as ISO_LEFT_TAB, KP_Tab as KP_TAB, Tab as TAB},
        };

        let control = Modifiers::CONTROL_MASK;
        let shift = Modifiers::SHIFT_MASK;
        if modifiers != control && modifiers != control | shift {
            return None;
        }
        match key {
            ISO_LEFT_TAB => Some(true),
            TAB | KP_TAB => Some(modifiers.contains(shift)),
            _ => None,
        }
    }

    #[cfg(target_os = "linux")]
    fn register_editor_shortcuts(window: WebviewWindow) -> tauri::Result<()> {
        let gtk_window = window.gtk_window()?;
        gtk_window.connect_key_press_event(move |_, event| {
            let modifiers = event.state() & gtk::accelerator_get_default_mod_mask();
            let Some(backward) = tab_cycle_direction(event.keyval(), modifiers) else {
                return Propagation::Proceed;
            };
            // Consume the shortcut before GTK can use it to move focus.
            let _ = window.emit_to(window.label(), "offish-cycle-tab", backward);
            Propagation::Stop
        });
        Ok(())
    }

    pub fn run() {
        tauri::Builder::default()
            .setup(|app| {
                let config = app.path().app_config_dir()?;
                let data = app.path().app_local_data_dir()?;
                #[cfg(target_os = "linux")]
                offish::agent::acp::auth::initialize(data.join("opencode"));
                let mut current = Runtime::new(config, data);
                if let Ok(catalog) = current.catalog.load() {
                    if let Some(record) = catalog.recent().cloned() {
                        current.activate(record);
                    }
                }
                if let Some(path) = std::env::args_os().nth(1) {
                    if let Err(error) =
                        current.request_folders(vec![PathBuf::from(path)], FolderAction::Open)
                    {
                        current.warning = Some(format!("Could not open folder: {error}"));
                    }
                }
                app.manage(Mutex::new(current));
                app.manage(ReviewControl::default());
                if let Some(window) = app.get_webview_window("main") {
                    register_editor_shortcuts(window)?;
                }
                Ok(())
            })
            .on_window_event(|window, event| {
                if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    let _ = window.emit("offish-close-request", ());
                }
            })
            .invoke_handler(tauri::generate_handler![
                desktop_theme,
                choose_folder,
                confirm_workspace_folders,
                workspace_ai_notice,
                markdown_preview,
                choose_file,
                choose_docx,
                discard_docx_selection,
                import_docx,
                cancel_docx_import,
                choose_pdf,
                discard_pdf_selection,
                import_pdf,
                cancel_pdf_import,
                list_export_templates,
                check_export_template,
                import_export_template,
                remove_export_template,
                #[cfg(target_os = "linux")]
                choose_export_destination,
                #[cfg(target_os = "linux")]
                export_document,
                #[cfg(target_os = "linux")]
                cancel_export,
                inspect_pdf_derivative,
                render_pdf_page_preview,
                read_pdf_review_page,
                copy_text,
                clipboard_text,
                workspace_state,
                remember_open_documents,
                create_workspace,
                add_workspace_folders,
                open_saved_workspace,
                remove_workspace_root,
                rename_workspace,
                close_workspace,
                list_chats,
                change_chat,
                conversation_history,
                chat_settings,
                save_chat_settings,
                clear_conversation,
                saved_document_review,
                document_review_batch,
                stop_document_review,
                preview_provider_transfer,
                decline_provider_transfer,
                send_workspace_turn,
                prepare_agent_turn,
                approve_agent_turn,
                poll_agent_turn,
                cancel_agent_turn,
                resolve_agent_creation,
                resolve_agent_changeset,
                recover_workspace_changeset,
                keep_interrupted_changeset,
                undo_workspace_changeset,
                undo_agent_creation,
                native_fixture_status,
                revoke_native_fixture_access,
                chatgpt_connected,
                provider_models,
                connect_chatgpt,
                disconnect_chatgpt,
                opencode_connected,
                connect_opencode,
                poll_opencode_login,
                cancel_opencode_login,
                use_public_opencode,
                disconnect_opencode,
                cursor_connected,
                connect_cursor,
                disconnect_cursor,
                list_directory,
                open_containing_folder,
                search_workspace,
                find_workspace_names,
                open_markdown_url,
                create_entry,
                rename_entry,
                move_entry,
                duplicate_entry,
                trash_entry,
                delete_entry,
                list_trash,
                empty_trash,
                restore_entry,
                read_document,
                git_file_details,
                git_commit_saved_file,
                sheet_view,
                sheet_review,
                sheet_clipboard_write,
                sheet_clipboard_read,
                sheet_formula,
                sheet_link_names,
                name_sheet_link,
                sheet_stamps,
                publish_sheet_upgrade,
                save_document,
                save_source_edits,
                pending_ai_edit,
                stage_ai_edit,
                decide_ai_edit,
                accept_review_hunk,
                note_review_decision,
                rollback_provider_sessions,
                reject_fixture_review,
                review_history,
                restore_review_checkpoint,
                delete_review_checkpoint,
                review_preimage,
                keep_disk_after_review_conflict,
                inspect_table_cell,
                edit_table_cell,
                read_preview_image,
                store_markdown_image,
                read_standalone_image,
                recovery_draft,
                discard_recovery,
                close_offish
            ])
            .run(tauri::generate_context!())
            .expect("run Offish");
    }

    #[cfg(test)]
    mod tests {
        #[cfg(target_os = "linux")]
        use super::tab_cycle_direction;
        use super::{CloseAction, Runtime, run_cursor_close, with_conversation};
        #[cfg(target_os = "linux")]
        use gtk::gdk::{
            ModifierType as Modifiers,
            keys::constants::{ISO_Left_Tab, Tab, w},
        };

        #[test]
        fn new_workspace_roots_require_confirmation_unless_the_preference_is_persisted() {
            use super::{FolderAction, FolderResult};
            use std::fs;

            let scratch =
                std::env::temp_dir().join(format!("offish-folder-notice-{}", std::process::id()));
            let config = scratch.join("config");
            let data = scratch.join("data");
            let first = scratch.join("first");
            let second = scratch.join("second");
            let third = scratch.join("third");
            for path in [&config, &first, &second, &third] {
                fs::create_dir_all(path).unwrap();
            }
            fs::write(
                config.join("workspaces.json"),
                r#"{"last":null,"saved":[]}"#,
            )
            .unwrap();
            let mut runtime = Runtime::new(config.clone(), data.clone());
            assert!(!runtime.catalog.load().unwrap().suppress_workspace_ai_notice);
            assert!(matches!(
                runtime
                    .request_folders(vec![first.clone()], FolderAction::Open)
                    .unwrap(),
                FolderResult::Notice { .. }
            ));
            assert!(runtime.confirm_folders(false, true).unwrap().is_none());
            assert!(runtime.active.is_none());
            assert!(runtime.catalog.load().unwrap().saved.is_empty());
            assert!(!runtime.catalog.load().unwrap().suppress_workspace_ai_notice);
            assert!(runtime.confirm_folders(true, false).is_err());
            runtime
                .request_folders(vec![first.clone()], FolderAction::Open)
                .unwrap();
            assert!(matches!(
                runtime.confirm_folders(true, false).unwrap(),
                Some(FolderResult::Workspace { .. })
            ));
            let saved = runtime.catalog.load().unwrap().recent().unwrap().clone();
            assert!(matches!(
                runtime
                    .request_folders(vec![second.clone()], FolderAction::Add)
                    .unwrap(),
                FolderResult::Notice { .. }
            ));
            assert_eq!(runtime.active.as_ref().unwrap().record, saved);
            assert!(runtime.confirm_folders(false, false).unwrap().is_none());
            runtime
                .request_folders(vec![second.clone()], FolderAction::Add)
                .unwrap();
            runtime.confirm_folders(true, true).unwrap();
            assert!(runtime.catalog.load().unwrap().suppress_workspace_ai_notice);

            let mut restarted = Runtime::new(config, data);
            assert!(matches!(
                restarted
                    .request_folders(vec![third.clone()], FolderAction::Open)
                    .unwrap(),
                FolderResult::Workspace { .. }
            ));
            restarted
                .catalog
                .update(|catalog| {
                    catalog.suppress_workspace_ai_notice = false;
                    Ok(())
                })
                .unwrap();
            assert!(matches!(
                restarted
                    .request_folders(vec![third], FolderAction::Open)
                    .unwrap(),
                FolderResult::Workspace { .. }
            ));
            let path = first.join("note.md");
            fs::write(&path, "original").unwrap();
            assert!(matches!(
                restarted
                    .request_folders(vec![first], FolderAction::OpenFile(path))
                    .unwrap(),
                FolderResult::Notice { .. }
            ));
            assert!(matches!(
                restarted.confirm_folders(true, false).unwrap(),
                Some(FolderResult::File(_))
            ));
            assert!(matches!(
                restarted
                    .request_folders(vec![second], FolderAction::Open)
                    .unwrap(),
                FolderResult::Notice { .. }
            ));
            fs::remove_dir_all(scratch).unwrap();
        }

        #[test]
        fn chat_close_blocks_same_chat_requests_and_releases_the_reservation_on_failure() {
            use offish::workspace::context::history::ChatAction;
            use std::{
                fs, io,
                sync::{Mutex, mpsc},
                thread,
                time::Duration,
            };

            let scratch = std::env::temp_dir().join(format!(
                "offish-chat-close-test-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            let workspace = scratch.join("workspace");
            fs::create_dir_all(&workspace).unwrap();
            let mut runtime = Runtime::new(scratch.join("config"), scratch.join("data"));
            let record = runtime.remember(vec![workspace]).unwrap();
            runtime.activate(record);
            let scope = runtime.chat_scope;
            let state = Mutex::new(runtime);
            with_conversation(&state, scope, 1, |_, _, _, history| {
                history.change(None, ChatAction::New)
            })
            .unwrap();

            thread::scope(|threads| {
                let (started_tx, started_rx) = mpsc::channel();
                let (release_tx, release_rx) = mpsc::channel();
                let state = &state;
                let closing = threads.spawn(move || {
                    run_cursor_close(state, scope, 1, CloseAction::Clear, |_| {
                        started_tx.send(()).unwrap();
                        release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
                        Err(io::Error::other("test cleanup failure"))
                    })
                });
                started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
                let same: super::Response<()> = with_conversation(state, scope, 1, |_, _, _, _| {
                    panic!("the same-chat operation must never run");
                });
                let other = with_conversation(state, scope, 2, |_, _, _, history| history.load());
                release_tx.send(()).unwrap();
                assert_eq!(
                    closing.join().unwrap().err().as_deref(),
                    Some("test cleanup failure")
                );
                assert_eq!(same, Err("This chat is already closing.".into()));
                assert!(other.is_ok());
            });

            let joined = thread::scope(|threads| {
                threads
                    .spawn(|| {
                        run_cursor_close(&state, scope, 1, CloseAction::Clear, |_| {
                            panic!("test drain panic")
                        })
                    })
                    .join()
            });
            assert!(joined.is_err());
            run_cursor_close(
                &state,
                scope,
                1,
                CloseAction::Clear,
                offish::agent::CursorDrain::finish,
            )
            .unwrap();
            let generation =
                with_conversation(&state, scope, 1, |_, _, _, history| history.generation());
            assert_eq!(generation, Ok(1));
            fs::remove_dir_all(scratch).unwrap();
        }

        #[test]
        fn embedded_editor_matches_the_frontend_bundle() {
            let context: tauri::Context<tauri::Wry> = tauri::generate_context!();
            let editor = context
                .assets()
                .get(&"editor.js".into())
                .expect("the embedded editor must be readable");
            assert!(editor.as_ref() == include_bytes!("../web/editor.js"));
        }

        #[test]
        #[cfg(target_os = "linux")]
        fn control_tab_recognizes_both_native_shifted_forms() {
            let control = Modifiers::CONTROL_MASK;
            let shift = Modifiers::SHIFT_MASK;
            assert_eq!(tab_cycle_direction(Tab, control), Some(false));
            assert_eq!(tab_cycle_direction(Tab, control | shift), Some(true));
            assert_eq!(
                tab_cycle_direction(ISO_Left_Tab, control | shift),
                Some(true)
            );
            assert_eq!(tab_cycle_direction(ISO_Left_Tab, control), Some(true));
        }

        #[test]
        #[cfg(target_os = "linux")]
        fn ordinary_focus_and_other_shortcuts_pass_through() {
            let control = Modifiers::CONTROL_MASK;
            let shift = Modifiers::SHIFT_MASK;
            let alt = Modifiers::MOD1_MASK;
            assert_eq!(tab_cycle_direction(Tab, Modifiers::empty()), None);
            assert_eq!(tab_cycle_direction(ISO_Left_Tab, shift), None);
            assert_eq!(tab_cycle_direction(Tab, alt), None);
            assert_eq!(tab_cycle_direction(Tab, control | alt), None);
            assert_eq!(tab_cycle_direction(w, control), None);
        }
    }
}

fn main() {
    #[cfg(any(target_os = "linux", windows))]
    if let Some(code) = offish::agent::startup_driver() {
        std::process::exit(code);
    }
    #[cfg(any(target_os = "linux", windows))]
    desktop::run();
    #[cfg(not(any(target_os = "linux", windows)))]
    eprintln!("The Phase 1 desktop build currently supports Linux and Windows.");
}
