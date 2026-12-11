#[cfg(windows)]
mod windows_shell;

#[cfg(any(target_os = "linux", windows))]
mod desktop {
    #[cfg(windows)]
    use crate::windows_shell::register_tab_shortcuts;
    #[cfg(target_os = "linux")]
    use gtk::{gdk, glib::Propagation, prelude::*};
    use offish::agent::codex::auth::AccountStore;
    use offish::agent::cursor::auth::AccountStore as CursorAccountStore;
    use offish::agent::{
        Conversation, CreationReceipt, FixtureAccess, FixtureScope, Prepared, Request, Update,
    };
    use offish::docx::{self, ImportControl};
    use offish::markdown::SourceEdits;
    use offish::markdown::table_cell::{self, TableCell, TableCellAddress};
    use offish::pdf;
    use offish::workspace::context::history::{ChatAction, ChatList, HistoryStore, Message};
    use offish::workspace::git::{GitCommitOutcome, GitFileDetails};
    use offish::workspace::review::{Acceptance, Proposal, ReviewHistory};
    use offish::workspace::search::{NameHit, SearchIndex, SearchReport, SearchRoot};
    use offish::workspace::{Document, Entry, PreviewImage, Save, TrashEntry, Workspace};
    use offish::workspaces::{ActiveWorkspace, CatalogStore, SavedWorkspace, canonical_roots};
    use std::{
        collections::{HashMap, HashSet},
        io,
        path::PathBuf,
        sync::{Arc, Mutex},
    };
    use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};

    type Current = Mutex<Runtime>;
    type Response<T> = Result<T, String>;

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
        import_job: Option<ActiveImport>,
        docx_selection: Option<HostSelection>,
        next_docx_selection: u64,
        pdf_selection: Option<HostSelection>,
        next_pdf_selection: u64,
        closing: HashSet<(u64, u32)>,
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
                private_paths: vec![config, data],
                import_job: None,
                docx_selection: None,
                next_docx_selection: 0,
                pdf_selection: None,
                next_pdf_selection: 0,
                closing: HashSet::new(),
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
            self.conversations.clear();
            self.chat_scope += 1;
            self.creation_receipt = None;
            self.docx_selection = None;
            self.pdf_selection = None;
            self.active = workspace;
            self.search = Arc::default();
        }

        fn remember(&mut self, paths: Vec<PathBuf>) -> io::Result<SavedWorkspace> {
            let roots = canonical_roots(paths)?;
            self.catalog.update(|catalog| catalog.remember(roots))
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

    #[tauri::command]
    async fn codex_models(
        state: State<'_, Current>,
    ) -> Response<offish::agent::codex::ModelCatalog> {
        account_operation(state, offish::agent::codex::models).await
    }

    #[tauri::command]
    async fn connect_chatgpt(state: State<'_, Current>) -> Response<()> {
        account_operation(state, |accounts| {
            offish::agent::codex::check_runtime()?;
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
    async fn cursor_connected(state: State<'_, Current>) -> Response<bool> {
        cursor_account_operation(state, CursorAccountStore::connected).await
    }

    #[tauri::command]
    async fn cursor_models(
        state: State<'_, Current>,
    ) -> Response<offish::agent::cursor::ModelCatalog> {
        cursor_account_operation(state, offish::agent::cursor::models).await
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
    fn cancel_agent_turn(
        state: State<'_, Current>,
        scope: u64,
        chat_id: u32,
        id: String,
    ) -> Response<Option<Message>> {
        with_conversation(&state, scope, chat_id, |conversation, _, _, history| {
            conversation.cancel(&id, history)
        })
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
                "Choose a PDF" => Some(("PDF documents", "*.pdf")),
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
        let (send, receive) = tauri::async_runtime::channel(1);
        let owner = app.get_webview_window("main");
        app.run_on_main_thread(move || {
            let parent = owner.and_then(|window| window.gtk_window().ok());
            let picker = gtk::FileChooserNative::new(
                Some(title),
                parent.as_ref(),
                if folder {
                    gtk::FileChooserAction::SelectFolder
                } else {
                    gtk::FileChooserAction::Open
                },
                Some("Open"),
                Some("Cancel"),
            );
            picker.set_modal(true);
            picker.set_select_multiple(multiple);
            if let Some(folder) = initial_folder {
                picker.set_current_folder(folder);
            }
            if title == "Choose a Word document" {
                let filter = gtk::FileFilter::new();
                filter.set_name(Some("Word documents"));
                filter.add_mime_type(
                    "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
                );
                filter.add_pattern("*.docx");
                filter.add_pattern("*.DOCX");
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
    async fn choose_folder(app: AppHandle) -> Response<Option<String>> {
        select_workspace(&app, "Open workspace folder", false).await
    }

    #[tauri::command]
    async fn create_workspace(app: AppHandle) -> Response<Option<String>> {
        select_workspace(&app, "Create workspace", true).await
    }

    async fn select_workspace(
        app: &AppHandle,
        title: &'static str,
        multiple: bool,
    ) -> Response<Option<String>> {
        let Some(paths) = pick_paths(app, title, true, multiple, None).await? else {
            return Ok(None);
        };
        let state = app.state::<Current>();
        let mut current = state.lock().map_err(|error| error.to_string())?;
        let record = current.remember(paths).map_err(|error| error.to_string())?;
        Ok(Some(current.activate(record)))
    }

    #[tauri::command]
    async fn add_workspace_folders(app: AppHandle) -> Response<Option<String>> {
        let Some(paths) = pick_paths(&app, "Add folders to workspace", true, true, None).await?
        else {
            return Ok(None);
        };
        let state = app.state::<Current>();
        let mut current = state.lock().map_err(|error| error.to_string())?;
        let roots = canonical_roots(paths).map_err(|error| error.to_string())?;
        let Some(active) = &current.active else {
            let record = current
                .catalog
                .update(|catalog| catalog.remember(roots))
                .map_err(|error| error.to_string())?;
            return Ok(Some(current.activate(record)));
        };
        let record = current
            .catalog
            .update(|catalog| catalog.add_roots(&active.record, roots))
            .map_err(|error| error.to_string())?;
        let name = record.name();
        let Runtime {
            active, recovery, ..
        } = &mut *current;
        if let Some(active) = active {
            active.extend(record, recovery);
        }
        Ok(Some(name))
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
        current.conversations.clear();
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
    async fn choose_file(app: AppHandle, preserve_workspace: bool) -> Response<Option<PickedFile>> {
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
                return Ok(Some(PickedFile {
                    workspace: workspace.record.name(),
                    path: relative,
                    switched: false,
                }));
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
        let roots = canonical_roots(vec![parent.into()]).map_err(|error| error.to_string())?;
        let mut workspace = ActiveWorkspace::open(
            SavedWorkspace {
                id: 0,
                roots,
                custom_name: None,
                retired_root_ids: Default::default(),
            },
            &current.recovery,
        );
        let relative = workspace
            .selected_file(&path)
            .map_err(|error| error.to_string())?
            .ok_or("The selected file is outside its workspace.")?;
        workspace.record = current
            .catalog
            .update(|catalog| catalog.remember(workspace.record.roots.clone()))
            .map_err(|error| error.to_string())?;
        let name = workspace.record.name();
        current.replace_workspace(Some(workspace));
        current.warning = None;
        Ok(Some(PickedFile {
            workspace: name,
            path: relative,
            switched: true,
        }))
    }

    #[derive(serde::Serialize)]
    struct PickedDocx {
        source: String,
        label: String,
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

    #[derive(serde::Serialize)]
    struct WorkspaceState {
        name: Option<String>,
        id: Option<u64>,
        saved: Vec<WorkspaceTile>,
        warning: Option<String>,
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
        Ok(WorkspaceState {
            name: current.active.as_ref().map(|active| active.record.name()),
            id: current.active.as_ref().map(|active| active.record.id),
            saved,
            warning,
        })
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
            offish::workspace::search::find_names(&roots, &private_paths, &query)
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
    fn accept_review_hunk(
        state: State<'_, Current>,
        path: String,
        proposal: Proposal,
        hunk_id: String,
        fixture_chat: Option<u32>,
    ) -> Response<Acceptance> {
        let current = state
            .lock()
            .map_err(|_| "Workspace state is unavailable.")?;
        let workspace = current.active.as_ref().ok_or("Open a workspace first.")?;
        let (_, root, relative) = workspace.route(&path).map_err(|error| error.to_string())?;
        let accept = || {
            if proposal.path != relative {
                return Err(io::Error::other("The proposal targets another document."));
            }
            root.accept_proposal(&proposal, std::slice::from_ref(&hunk_id))
        };
        if !offish::agent::native_fixture_enabled() {
            return accept().map_err(|error| error.to_string());
        }
        let history = HistoryStore::new(&current.chat, workspace)
            .map_err(|error| error.to_string())?
            .for_chat(fixture_chat.unwrap_or(0));
        offish::agent::resolve_fixture_review(workspace, &history, &path, &proposal, Some(hunk_id))
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "No fixture edit was applied.".into())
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
    fn register_tab_shortcuts(window: WebviewWindow) -> tauri::Result<()> {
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
                let mut current = Runtime::new(config, data);
                if let Some(path) = std::env::args_os().nth(1) {
                    match current.remember(vec![PathBuf::from(path)]) {
                        Ok(record) => {
                            current.activate(record);
                        }
                        Err(error) => {
                            current.warning = Some(format!("Could not open folder: {error}"))
                        }
                    }
                } else if let Ok(catalog) = current.catalog.load() {
                    if let Some(record) = catalog.recent().cloned() {
                        current.activate(record);
                    }
                }
                app.manage(Mutex::new(current));
                if let Some(window) = app.get_webview_window("main") {
                    register_tab_shortcuts(window)?;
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
                choose_folder,
                choose_file,
                choose_docx,
                discard_docx_selection,
                import_docx,
                cancel_docx_import,
                choose_pdf,
                discard_pdf_selection,
                import_pdf,
                cancel_pdf_import,
                copy_text,
                clipboard_text,
                workspace_state,
                create_workspace,
                add_workspace_folders,
                open_saved_workspace,
                remove_workspace_root,
                rename_workspace,
                close_workspace,
                list_chats,
                change_chat,
                conversation_history,
                clear_conversation,
                prepare_agent_turn,
                approve_agent_turn,
                poll_agent_turn,
                cancel_agent_turn,
                resolve_agent_creation,
                undo_agent_creation,
                native_fixture_status,
                revoke_native_fixture_access,
                chatgpt_connected,
                codex_models,
                connect_chatgpt,
                disconnect_chatgpt,
                cursor_connected,
                cursor_models,
                connect_cursor,
                disconnect_cursor,
                list_directory,
                search_workspace,
                find_workspace_names,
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
                save_document,
                save_source_edits,
                accept_review_hunk,
                reject_fixture_review,
                review_history,
                restore_review_checkpoint,
                delete_review_checkpoint,
                review_preimage,
                keep_disk_after_review_conflict,
                inspect_table_cell,
                edit_table_cell,
                read_preview_image,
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
