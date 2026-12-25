//! Connector registration, declarations and host workspace-route policy.
use super::{Adapter, Event, Provider, ProviderContext, cursor, provider::WorkspaceTools};
use crate::{
    workspace::context::history::{FollowUp, HistoryStore, SessionResume},
    workspaces::ActiveWorkspace,
};
#[cfg(test)]
use std::cell::RefCell;
use std::{any::Any, io, path::PathBuf, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum WorkspaceRoute {
    Native,
    Mediated,
    Dedicated,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Declaration {
    pub driver: Provider,
    pub native_workspace: bool,
    pub isolated_commands: bool,
    pub mediated_research: bool,
    pub requires_verified_account: bool,
    pub allows_turn_only: bool,
    pub workspace_key: Option<&'static str>,
}

#[derive(Clone, Copy)]
pub(crate) struct Operation {
    pub workspace_chat: bool,
    pub pdf: bool,
    pub review: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AccountEligibility<'a> {
    Verified(&'a str),
    TurnOnly,
    Unavailable,
}

impl<'a> AccountEligibility<'a> {
    pub(crate) fn from_account(declaration: Declaration, account: Option<&'a str>) -> Self {
        match account {
            Some(account) => Self::Verified(account),
            None if declaration.allows_turn_only => Self::TurnOnly,
            None if declaration.requires_verified_account => Self::Unavailable,
            None => Self::TurnOnly,
        }
    }
}

pub(crate) struct Stores<'a> {
    pub codex: Option<&'a super::codex::auth::AccountStore>,
    pub cursor: Option<&'a cursor::auth::AccountStore>,
}

pub(super) struct BoundTurn {
    pub subject: Option<String>,
    pub adapter: Box<dyn Adapter>,
}

pub(super) struct SessionInput<'a> {
    pub workspace: &'a ActiveWorkspace,
    pub history: &'a HistoryStore,
    pub cursor_accounts: Option<&'a cursor::auth::AccountStore>,
    pub generation: u64,
    pub followup: Vec<FollowUp>,
    pub filesystem: bool,
    pub history_route: super::provider::Route<'a>,
    pub workspace_access: bool,
    pub account: Option<&'a str>,
}

pub(super) struct SessionPrep {
    pub generation: u64,
    pub followup: Vec<FollowUp>,
    pub binding: SessionBinding,
}

#[derive(Clone, Default, serde::Serialize)]
pub(super) struct SessionBinding {
    #[serde(skip)]
    state: Option<Arc<dyn Any + Send + Sync>>,
    #[serde(skip)]
    pub history_account: Option<String>,
    #[serde(skip)]
    pub private_history: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub continuity: Option<String>,
    // Existing IPC disclosure for mediated Cursor turns.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor_route: Option<cursor::Route>,
}

impl SessionBinding {
    fn state<T: Any>(&self) -> Option<&T> {
        self.state.as_ref()?.downcast_ref()
    }
}

struct CodexBinding(String);

pub(super) trait Connector {
    fn declaration(&self) -> Declaration;
    fn bind(&self, stores: Stores<'_>) -> io::Result<BoundTurn>;
    fn current_subject(&self, stores: Stores<'_>) -> io::Result<Option<String>>;
    fn revalidate_account(&self, prepared: Option<&str>, stores: Stores<'_>) -> io::Result<()> {
        if self.declaration().driver == Provider::Codex && super::native::fixture_switch() {
            return Ok(());
        }
        let current = self.current_subject(stores)?;
        if current.as_deref() != prepared {
            return Err(io::Error::other(
                "The provider account changed. Send the message again.",
            ));
        }
        Ok(())
    }
    fn prepare_session(&self, input: SessionInput<'_>) -> io::Result<SessionPrep> {
        Ok(SessionPrep {
            generation: input.generation,
            followup: input.followup,
            binding: SessionBinding::default(),
        })
    }
    fn validate_prepared(
        &self,
        prepared: &super::Prepared,
        workspace: &ActiveWorkspace,
        history: &HistoryStore,
    ) -> io::Result<()> {
        let _ = (prepared, workspace, history);
        Ok(())
    }
    fn revalidate_dispatch(
        &self,
        prepared: &super::Prepared,
        workspace: &ActiveWorkspace,
        history: &HistoryStore,
        stores: Stores<'_>,
    ) -> io::Result<()> {
        let _ = (prepared, workspace, history, stores);
        Ok(())
    }
    fn confirm_under_lease(&self, input: &LeaseInput<'_>) -> io::Result<()> {
        let _ = input;
        Ok(())
    }
    fn allows_inline_documents(&self, _mode: super::Mode, _creating: bool) -> bool {
        false
    }

    fn attachment_budget(&self, _prepared: &super::Prepared) -> usize {
        0
    }

    fn lease_dispatch(&self, _input: &LeaseInput<'_>) -> io::Result<Dispatch> {
        Ok(Dispatch::default())
    }
}

pub(super) struct LeaseInput<'a> {
    pub prepared: &'a super::Prepared,
    pub workspace: &'a ActiveWorkspace,
    pub history: &'a HistoryStore,
    pub message_id: &'a str,
    pub session_account: &'a str,
}

#[derive(Default)]
pub(super) struct Dispatch {
    state: Option<Box<dyn Any + Send>>,
    session: Option<Box<dyn SessionLifecycle>>,
}

impl Dispatch {
    fn new(state: impl Any + Send, session: Option<Box<dyn SessionLifecycle>>) -> Self {
        Self {
            state: Some(Box::new(state)),
            session,
        }
    }

    pub(super) fn start(
        self,
        adapter: &dyn Adapter,
        mut context: ProviderContext<'_>,
    ) -> (
        Box<dyn Iterator<Item = Event> + Send>,
        Option<Box<dyn SessionLifecycle>>,
    ) {
        context.dispatch_state = self.state;
        (adapter.start(context), self.session)
    }
}

/// A resumable protocol session. The host holds the lease and drains the worker
/// before calling any terminal hook.
pub(super) trait SessionLifecycle: Send {
    fn seal_cancel(&self, history: &HistoryStore, account: &str) -> io::Result<()>;
    fn finish(&self, completed: bool) -> io::Result<()>;
    fn retire_cancelled(&self) -> io::Result<()>;

    fn cleanup(&self) {
        let _ = self.retire_cancelled();
    }
}

struct CodexSession(PathBuf);

impl SessionLifecycle for CodexSession {
    fn seal_cancel(&self, history: &HistoryStore, account: &str) -> io::Result<()> {
        history.seal_cancelled_turn(Provider::Codex, account)
    }

    fn finish(&self, completed: bool) -> io::Result<()> {
        if completed {
            Ok(())
        } else {
            self.retire_cancelled()
        }
    }

    fn retire_cancelled(&self) -> io::Result<()> {
        super::session_state::remove(&self.0)
    }
}

struct CursorSession(cursor::Place);

impl SessionLifecycle for CursorSession {
    fn seal_cancel(&self, history: &HistoryStore, account: &str) -> io::Result<()> {
        // Either the ledger seal or the marker can prevent a cancelled resume.
        let sealed = history.seal_cancelled_turn(Provider::Cursor, account);
        let marked = cursor::mark_uncertain(&self.0);
        marked.or(sealed)
    }

    fn finish(&self, completed: bool) -> io::Result<()> {
        if completed {
            let _ = cursor::commit_resumable(&self.0);
        } else {
            let _ = self.retire_cancelled();
        }
        Ok(())
    }

    fn retire_cancelled(&self) -> io::Result<()> {
        cursor::retire_cancelled(&self.0)
    }

    fn cleanup(&self) {
        let _ = cursor::retire_for_cleanup(&self.0);
    }
}

fn cursor_place(
    workspace: &ActiveWorkspace,
    history: &HistoryStore,
    generation: u64,
) -> cursor::Place {
    cursor::Place {
        root: history.directory().to_owned(),
        workspace: workspace.record.id,
        chat: history.chat_id(),
        generation,
    }
}

// Adapter is crate-private; the composition point stays inside the agent module.

struct CodexConnector;
struct CursorConnector;
struct OpencodeConnector;
struct OfflineConnector;

impl Connector for CodexConnector {
    fn declaration(&self) -> Declaration {
        Declaration {
            driver: Provider::Codex,
            native_workspace: true,
            isolated_commands: cfg!(target_os = "linux"),
            mediated_research: true,
            requires_verified_account: true,
            allows_turn_only: false,
            workspace_key: Some("codex-workspace-v1"),
        }
    }
    fn bind(&self, stores: Stores<'_>) -> io::Result<BoundTurn> {
        let store = stores
            .codex
            .ok_or_else(|| io::Error::other("ChatGPT sign-in is unavailable."))?;
        if super::native::fixture_switch() {
            return Ok(BoundTurn {
                subject: None,
                adapter: Box::new(super::codex::Codex(store.clone())),
            });
        }
        #[cfg(test)]
        if let Some(subject) = test_codex_subject() {
            let pinned = super::codex::auth::AccountStore::synthetic(&subject);
            return Ok(BoundTurn {
                subject: Some(subject),
                adapter: Box::new(super::codex::Codex(pinned)),
            });
        }
        let (pinned, subject) = store.bind_turn()?;
        Ok(BoundTurn {
            subject: Some(subject),
            adapter: Box::new(super::codex::Codex(pinned)),
        })
    }
    fn current_subject(&self, stores: Stores<'_>) -> io::Result<Option<String>> {
        #[cfg(test)]
        if let Some(subject) = test_codex_subject() {
            return Ok(Some(subject));
        }
        let store = stores
            .codex
            .ok_or_else(|| io::Error::other("ChatGPT sign-in is unavailable."))?;
        Ok(Some(store.bind_turn()?.1))
    }
    fn prepare_session(&self, input: SessionInput<'_>) -> io::Result<SessionPrep> {
        let binding = if !input.filesystem
            && let Some(account) = input.history_route.codex_binding()
        {
            SessionBinding {
                history_account: Some(account.clone()),
                private_history: true,
                state: Some(Arc::new(CodexBinding(account))),
                ..SessionBinding::default()
            }
        } else {
            SessionBinding::default()
        };
        Ok(SessionPrep {
            generation: input.generation,
            followup: input.followup,
            binding,
        })
    }
    fn validate_prepared(
        &self,
        prepared: &super::Prepared,
        workspace: &ActiveWorkspace,
        history: &HistoryStore,
    ) -> io::Result<()> {
        if prepared.document_count != 0
            && let Some(CodexBinding(account)) = prepared.session.state()
            && let Some(generation) = prepared.history_revision
        {
            history
                .session_resume(Provider::Codex, account)
                .and_then(|route| {
                    if route == SessionResume::Continue {
                        super::session_state::require_document_tool(
                            history.directory(),
                            workspace.record.id,
                            history.chat_id(),
                            generation,
                        )?;
                    }
                    Ok(())
                })?;
        }
        Ok(())
    }
    fn confirm_under_lease(&self, input: &LeaseInput<'_>) -> io::Result<()> {
        let prepared = input.prepared;
        if prepared.document_count != 0
            && let Some(CodexBinding(account)) = prepared.session.state()
            && let Some(generation) = prepared.history_revision
            && input
                .history
                .dispatched_session_handle(Provider::Codex, account, input.message_id, generation)?
                .is_some()
        {
            super::session_state::require_document_tool(
                input.history.directory(),
                input.workspace.record.id,
                input.history.chat_id(),
                generation,
            )?;
        }
        Ok(())
    }
    fn allows_inline_documents(&self, _mode: super::Mode, _creating: bool) -> bool {
        true
    }
    fn attachment_budget(&self, prepared: &super::Prepared) -> usize {
        if native(prepared.workspace_route) {
            0
        } else {
            super::codex::MAX_ATTACHMENT_BYTES
        }
    }
    fn lease_dispatch(&self, input: &LeaseInput<'_>) -> io::Result<Dispatch> {
        let prepared = input.prepared;
        let mut research_followup = Vec::new();
        let codex_session = if prepared.pdf_source.is_some() || native(prepared.workspace_route) {
            None
        } else if let Some(CodexBinding(account)) = prepared.session.state() {
            let generation = prepared
                .history_revision
                .ok_or_else(|| io::Error::other("Codex sessions require a saved chat."))?;
            let handle = input.history.dispatched_session_handle(
                Provider::Codex,
                account,
                input.message_id,
                generation,
            )?;
            if handle.is_some()
                && prepared.mode == super::Mode::Ask
                && super::codex::is_workspace_recheck(&prepared.prompt)
            {
                research_followup = input.history.recent_codex_research_prompts(generation)?;
            }
            let state_dir = super::session_state::prepare(
                input.history.directory(),
                input.workspace.record.id,
                input.history.chat_id(),
                generation,
                handle.is_some(),
            )?;
            Some(super::codex::ProductionSession { state_dir, handle })
        } else {
            super::session_state::clear(
                input.history.directory(),
                input.workspace.record.id,
                input.history.chat_id(),
            )?;
            None
        };
        let lifecycle = codex_session.as_ref().map(|session| {
            Box::new(CodexSession(session.state_dir.clone())) as Box<dyn SessionLifecycle>
        });
        Ok(Dispatch::new(
            super::codex::DispatchState {
                session: codex_session,
                research_followup,
            },
            lifecycle,
        ))
    }
}

impl Connector for CursorConnector {
    fn declaration(&self) -> Declaration {
        Declaration {
            driver: Provider::Cursor,
            native_workspace: true,
            isolated_commands: false,
            mediated_research: true,
            requires_verified_account: false,
            allows_turn_only: true,
            workspace_key: Some("cursor-workspace-v1"),
        }
    }
    fn bind(&self, stores: Stores<'_>) -> io::Result<BoundTurn> {
        let store = stores
            .cursor
            .ok_or_else(|| io::Error::other("Cursor sign-in is unavailable."))?;
        Ok(BoundTurn {
            subject: cursor::verified_account(store)?,
            adapter: Box::new(cursor::Cursor::new(store.clone())),
        })
    }
    fn current_subject(&self, stores: Stores<'_>) -> io::Result<Option<String>> {
        let store = stores
            .cursor
            .ok_or_else(|| io::Error::other("Cursor sign-in is unavailable."))?;
        cursor::verified_account(store)
    }
    fn revalidate_account(&self, _prepared: Option<&str>, _stores: Stores<'_>) -> io::Result<()> {
        // Cursor approval revalidation stays on the existing approved binding,
        // including the turn-only unverified identity.
        Ok(())
    }
    fn prepare_session(&self, mut input: SessionInput<'_>) -> io::Result<SessionPrep> {
        let store = input
            .cursor_accounts
            .ok_or_else(|| io::Error::other("Cursor sign-in is unavailable."))?;
        let mut approval = cursor::Approval::prepare_for_route(
            cursor_place(input.workspace, input.history, input.generation),
            store,
            !input.filesystem,
        )?;
        if input.workspace_access && approval.verified_subject() != input.account {
            return Err(io::Error::other(
                "The Cursor account changed. Send the message again.",
            ));
        }
        if input.filesystem || input.history_route.cursor_fallback() {
            approval = approval.without_persistence();
        } else {
            if cursor::cancellation_pending(approval.place()) {
                input
                    .history
                    .release_cancelled_session(Provider::Cursor, approval.account())?;
            }
            let resume = input
                .history
                .session_resume(Provider::Cursor, approval.account())?;
            if resume == SessionResume::Retired {
                input.generation = input
                    .history
                    .advance_retired_generation(Provider::Cursor, approval.account())?;
                if !input.workspace_access {
                    input.followup = input.history.followup()?.1;
                }
                approval = cursor::Approval::prepare(
                    cursor_place(input.workspace, input.history, input.generation),
                    store,
                )?;
                if input
                    .history
                    .session_resume(Provider::Cursor, approval.account())?
                    != SessionResume::Continue
                    || cursor::cancellation_pending(approval.place())
                {
                    approval.suppress_resume();
                }
            } else if resume != SessionResume::Continue
                || cursor::cancellation_pending(approval.place())
            {
                approval.suppress_resume();
            }
        }
        if approval.route() == cursor::Route::Resume {
            input.followup.clear();
        }
        let continuity = (approval.route() == cursor::Route::Fresh && !input.followup.is_empty())
            .then(|| "new_session".into());
        Ok(SessionPrep {
            generation: input.generation,
            followup: input.followup,
            binding: SessionBinding {
                cursor_route: Some(approval.route()),
                history_account: Some(approval.account().to_owned()),
                continuity,
                state: Some(Arc::new(approval)),
                ..SessionBinding::default()
            },
        })
    }
    fn revalidate_dispatch(
        &self,
        prepared: &super::Prepared,
        workspace: &ActiveWorkspace,
        history: &HistoryStore,
        stores: Stores<'_>,
    ) -> io::Result<()> {
        let store = stores
            .cursor
            .ok_or_else(|| io::Error::other("Cursor sign-in is unavailable."))?;
        let approved = prepared
            .session
            .state::<cursor::Approval>()
            .ok_or_else(|| io::Error::other("Review the Cursor session before sending."))?;
        history.generation().and_then(|generation| {
            let place = cursor_place(workspace, history, generation);
            let resume = history.session_resume(Provider::Cursor, approved.account())?
                == SessionResume::Continue
                && !cursor::cancellation_pending(&place);
            approved.revalidate(place, store, resume)
        })
    }
    fn confirm_under_lease(&self, input: &LeaseInput<'_>) -> io::Result<()> {
        let prepared = input.prepared;
        if !native(prepared.workspace_route)
            && let Some(approval) = prepared.session.state::<cursor::Approval>()
            && let Some(generation) = prepared.history_revision
        {
            let handle = input.history.dispatched_session_handle(
                Provider::Cursor,
                input.session_account,
                input.message_id,
                generation,
            )?;
            if !approval.matches_handle(handle.as_deref()) {
                return Err(io::Error::other(
                    "The saved Cursor session does not match this chat. Send again to start fresh.",
                ));
            }
        }
        Ok(())
    }
    fn allows_inline_documents(&self, mode: super::Mode, creating: bool) -> bool {
        (mode == super::Mode::Ask || creating) && cursor::inline_enabled()
    }
    fn attachment_budget(&self, prepared: &super::Prepared) -> usize {
        if native(prepared.workspace_route)
            || prepared.session.cursor_route == Some(cursor::Route::Resume)
        {
            0
        } else {
            cursor::PROMPT_LIMIT
        }
    }
    fn lease_dispatch(&self, input: &LeaseInput<'_>) -> io::Result<Dispatch> {
        let Some(approval) = input.prepared.session.state::<cursor::Approval>().cloned() else {
            return Ok(Dispatch::default());
        };
        let lifecycle = approval.persisting().then(|| {
            Box::new(CursorSession(approval.place().clone())) as Box<dyn SessionLifecycle>
        });
        Ok(Dispatch::new(approval, lifecycle))
    }
}

impl Connector for OpencodeConnector {
    fn declaration(&self) -> Declaration {
        Declaration {
            driver: Provider::Opencode,
            native_workspace: false,
            isolated_commands: false,
            mediated_research: true,
            requires_verified_account: true,
            allows_turn_only: false,
            workspace_key: None,
        }
    }
    fn bind(&self, _stores: Stores<'_>) -> io::Result<BoundTurn> {
        #[cfg(target_os = "linux")]
        {
            let subject = self.current_subject(_stores)?;
            let expected = subject
                .clone()
                .ok_or_else(|| io::Error::other("Sign in to OpenCode first."))?;
            Ok(BoundTurn {
                subject,
                adapter: Box::new(super::acp::OpenCode::live(&expected)),
            })
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err(io::Error::other("OpenCode currently requires Linux."))
        }
    }
    fn current_subject(&self, _stores: Stores<'_>) -> io::Result<Option<String>> {
        #[cfg(target_os = "linux")]
        {
            super::acp::subject().map(Some)
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err(io::Error::other("OpenCode currently requires Linux."))
        }
    }
}

impl Connector for OfflineConnector {
    fn declaration(&self) -> Declaration {
        Declaration {
            driver: Provider::Offline,
            native_workspace: false,
            isolated_commands: false,
            mediated_research: false,
            requires_verified_account: false,
            allows_turn_only: true,
            workspace_key: None,
        }
    }
    fn bind(&self, _stores: Stores<'_>) -> io::Result<BoundTurn> {
        Ok(BoundTurn {
            subject: None,
            adapter: Box::new(super::Fixture),
        })
    }
    fn current_subject(&self, _stores: Stores<'_>) -> io::Result<Option<String>> {
        Ok(None)
    }
    fn revalidate_account(&self, _prepared: Option<&str>, _stores: Stores<'_>) -> io::Result<()> {
        Ok(())
    }
}

thread_local! {
    static TEST_RUNNER: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    #[cfg(test)]
    static TEST_CONNECTOR: RefCell<Option<TestConnector>> = const { RefCell::new(None) };
}

#[cfg(test)]
struct TestConnector {
    declaration: Declaration,
    session: Option<FixtureSession>,
    start: Box<dyn Fn(ProviderContext<'_>) -> Box<dyn Iterator<Item = Event> + Send>>,
}

#[cfg(test)]
#[derive(Clone, Default)]
struct FixtureSession {
    phases: Arc<std::sync::atomic::AtomicU8>,
}

#[cfg(test)]
impl FixtureSession {
    const ATTACHMENT_BUDGET: usize = 50_000;

    fn advance(&self, from: u8, to: u8) {
        use std::sync::atomic::Ordering::Relaxed;
        assert_eq!(self.phases.swap(to, Relaxed), from);
    }
}

#[cfg(test)]
impl SessionLifecycle for FixtureSession {
    fn seal_cancel(&self, _history: &HistoryStore, _account: &str) -> io::Result<()> {
        Ok(())
    }

    fn finish(&self, completed: bool) -> io::Result<()> {
        assert!(completed);
        self.advance(2, 3);
        Ok(())
    }

    fn retire_cancelled(&self) -> io::Result<()> {
        panic!("this fixture must complete")
    }
}

pub(crate) fn native_runner_available(driver: Provider) -> bool {
    if let Some(forced) = TEST_RUNNER.with(std::cell::Cell::get) {
        return forced;
    }
    if cfg!(target_os = "linux") {
        return matches!(driver, Provider::Codex | Provider::Cursor);
    }
    // Ordinary Windows sends stay on the mediated route. A candidate build
    // may enable Codex after the offline checks; Cursor stays unqualified
    // until its AppContainer startup is proven.
    cfg!(all(windows, feature = "windows-native-workspace-candidate")) && driver == Provider::Codex
}

pub(super) fn lookup(driver: Provider) -> Box<dyn Connector> {
    #[cfg(test)]
    if let Some(declaration) = TEST_CONNECTOR.with(|slot| {
        slot.borrow()
            .as_ref()
            .filter(|connector| connector.declaration.driver == driver)
            .map(|connector| connector.declaration)
    }) {
        return Box::new(RegisteredFixture(declaration));
    }
    match driver {
        Provider::Codex => Box::new(CodexConnector),
        Provider::Cursor => Box::new(CursorConnector),
        Provider::Opencode => Box::new(OpencodeConnector),
        Provider::Offline => Box::new(OfflineConnector),
    }
}

#[cfg(test)]
struct RegisteredDispatch;

#[cfg(test)]
impl Adapter for RegisteredDispatch {
    fn start(&self, context: ProviderContext<'_>) -> Box<dyn Iterator<Item = Event> + Send> {
        if let Some(session) = context.state::<FixtureSession>() {
            session.advance(1, 2);
        }
        TEST_CONNECTOR.with(|slot| {
            slot.borrow()
                .as_ref()
                .map(|connector| (connector.start)(context))
                .unwrap_or_else(|| Box::new(std::iter::empty()))
        })
    }
}

#[cfg(test)]
struct RegisteredFixture(Declaration);

#[cfg(test)]
impl Connector for RegisteredFixture {
    fn declaration(&self) -> Declaration {
        self.0
    }
    fn bind(&self, _stores: Stores<'_>) -> io::Result<BoundTurn> {
        Ok(BoundTurn {
            subject: Some("fixture".into()),
            adapter: Box::new(RegisteredDispatch),
        })
    }
    fn current_subject(&self, _stores: Stores<'_>) -> io::Result<Option<String>> {
        Ok(Some("fixture".into()))
    }
    fn prepare_session(&self, input: SessionInput<'_>) -> io::Result<SessionPrep> {
        FIXTURE_PREPARED.store(true, std::sync::atomic::Ordering::Release);
        let state = TEST_CONNECTOR
            .with(|slot| {
                slot.borrow()
                    .as_ref()
                    .and_then(|fixture| fixture.session.clone())
            })
            .map(|state| {
                state.advance(0, 1);
                Arc::new(state) as Arc<dyn Any + Send + Sync>
            });
        Ok(SessionPrep {
            generation: input.generation,
            followup: input.followup,
            binding: SessionBinding {
                state,
                ..SessionBinding::default()
            },
        })
    }
    fn allows_inline_documents(&self, _mode: super::Mode, _creating: bool) -> bool {
        true
    }

    fn attachment_budget(&self, prepared: &super::Prepared) -> usize {
        prepared
            .session
            .state::<FixtureSession>()
            .map_or(0, |_| FixtureSession::ATTACHMENT_BUDGET)
    }

    fn lease_dispatch(&self, input: &LeaseInput<'_>) -> io::Result<Dispatch> {
        Ok(input
            .prepared
            .session
            .state::<FixtureSession>()
            .map_or_else(Dispatch::default, |state| {
                Dispatch::new(state.clone(), Some(Box::new(state.clone())))
            }))
    }

    fn revalidate_dispatch(
        &self,
        _prepared: &super::Prepared,
        _workspace: &ActiveWorkspace,
        _history: &HistoryStore,
        _stores: Stores<'_>,
    ) -> io::Result<()> {
        FIXTURE_VALIDATED.store(true, std::sync::atomic::Ordering::Release);
        Ok(())
    }
}

pub(crate) fn declaration(driver: Provider) -> Declaration {
    lookup(driver).declaration()
}

pub(crate) fn potential_workspace(driver: Provider) -> WorkspaceTools {
    let declaration = declaration(driver);
    if !declaration.native_workspace || !native_runner_available(driver) {
        return WorkspaceTools::default();
    }
    WorkspaceTools {
        native_reads: true,
        private_writes: true,
        isolated_commands: declaration.isolated_commands,
        native_events: true,
        native_resume: false,
    }
}

pub(crate) fn resolve(
    declaration: Declaration,
    operation: Operation,
    account: AccountEligibility<'_>,
    grant: bool,
) -> WorkspaceRoute {
    if operation.pdf || operation.review || !operation.workspace_chat {
        return WorkspaceRoute::Dedicated;
    }
    let account_ok = match account {
        AccountEligibility::Verified(_) => true,
        AccountEligibility::TurnOnly => declaration.allows_turn_only,
        AccountEligibility::Unavailable => false,
    };
    if declaration.native_workspace
        && native_runner_available(declaration.driver)
        && grant
        && account_ok
    {
        return WorkspaceRoute::Native;
    }
    if declaration.mediated_research && grant {
        return WorkspaceRoute::Mediated;
    }
    WorkspaceRoute::Dedicated
}

pub(crate) fn native(route: WorkspaceRoute) -> bool {
    route == WorkspaceRoute::Native
}

pub(crate) fn workspace_key(driver: Provider) -> io::Result<&'static str> {
    declaration(driver)
        .workspace_key
        .ok_or_else(|| io::Error::other("Unsupported native workspace provider."))
}

#[cfg(test)]
thread_local! {
    static TEST_CODEX_SUBJECT: RefCell<Option<String>> = const { RefCell::new(None) };
}

#[cfg(test)]
static FIXTURE_PREPARED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(test)]
static FIXTURE_VALIDATED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(all(test, target_os = "linux"))]
static CANCEL_READY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(all(test, target_os = "linux"))]
static CANCEL_DIR: std::sync::Mutex<Option<std::path::PathBuf>> = std::sync::Mutex::new(None);

#[cfg(test)]
fn test_codex_subject() -> Option<String> {
    TEST_CODEX_SUBJECT.with(|slot| slot.borrow().clone())
}

#[cfg(test)]
fn force_codex_subject(subject: Option<&str>) {
    TEST_CODEX_SUBJECT.with(|slot| *slot.borrow_mut() = subject.map(str::to_owned));
}

#[cfg(test)]
pub(crate) fn force_runner(qualified: Option<bool>) {
    TEST_RUNNER.with(|slot| slot.set(qualified));
}

#[cfg(test)]
pub(super) fn register_test_connector(
    declaration: Option<Declaration>,
    start: Option<Box<dyn Fn(ProviderContext<'_>) -> Box<dyn Iterator<Item = Event> + Send>>>,
) {
    TEST_CONNECTOR.with(|slot| {
        *slot.borrow_mut() = match (declaration, start) {
            (Some(declaration), Some(start)) => Some(TestConnector {
                declaration,
                session: None,
                start,
            }),
            _ => None,
        };
    });
}

#[cfg(test)]
pub(crate) fn fixture_declaration(driver: Provider) -> Declaration {
    Declaration {
        driver,
        native_workspace: true,
        isolated_commands: false,
        mediated_research: true,
        requires_verified_account: false,
        allows_turn_only: true,
        workspace_key: Some("offline-workspace-v1"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ordinary() -> Operation {
        Operation {
            workspace_chat: true,
            pdf: false,
            review: false,
        }
    }

    #[test]
    fn route_matrix_covers_ask_edit_accounts_grants_and_dedicated_work() {
        force_runner(Some(true));
        let codex = declaration(Provider::Codex);
        let cursor = declaration(Provider::Cursor);
        assert_eq!(
            resolve(
                codex,
                ordinary(),
                AccountEligibility::Verified("acct"),
                true
            ),
            WorkspaceRoute::Native
        );
        assert_eq!(
            resolve(cursor, ordinary(), AccountEligibility::TurnOnly, true),
            WorkspaceRoute::Native
        );
        assert_eq!(
            resolve(codex, ordinary(), AccountEligibility::Unavailable, true),
            WorkspaceRoute::Mediated
        );
        assert_eq!(
            resolve(
                codex,
                ordinary(),
                AccountEligibility::Verified("acct"),
                false
            ),
            WorkspaceRoute::Dedicated
        );
        assert_eq!(
            resolve(
                declaration(Provider::Opencode),
                ordinary(),
                AccountEligibility::Verified("acct"),
                true
            ),
            WorkspaceRoute::Mediated
        );
        assert_eq!(
            resolve(
                declaration(Provider::Offline),
                ordinary(),
                AccountEligibility::TurnOnly,
                true
            ),
            WorkspaceRoute::Dedicated
        );
        assert_eq!(
            resolve(
                codex,
                Operation {
                    workspace_chat: true,
                    pdf: true,
                    review: false,
                },
                AccountEligibility::Verified("acct"),
                true
            ),
            WorkspaceRoute::Dedicated
        );
        assert_eq!(
            resolve(
                cursor,
                Operation {
                    workspace_chat: true,
                    pdf: false,
                    review: true,
                },
                AccountEligibility::TurnOnly,
                true
            ),
            WorkspaceRoute::Dedicated
        );
        let tools = potential_workspace(Provider::Codex);
        assert!(tools.native_reads && tools.isolated_commands);
        assert!(!potential_workspace(Provider::Cursor).isolated_commands);

        force_runner(Some(false));
        assert_eq!(
            resolve(
                declaration(Provider::Codex),
                ordinary(),
                AccountEligibility::Verified("acct"),
                true
            ),
            WorkspaceRoute::Mediated
        );
        assert!(!potential_workspace(Provider::Codex).native_reads);
        force_runner(None);
    }

    #[cfg(target_os = "linux")]
    fn fixture_start(context: ProviderContext<'_>) -> Box<dyn Iterator<Item = Event> + Send> {
        use super::super::{Mode, workspace};
        let research = context.research.clone();
        let mode = context.mode;
        workspace::spawn_native(
            research,
            "Fixture native workspace stopped.",
            move |grant, events, stop| {
                let root = workspace::private_dir("offish-fixture-connector")?;
                let cleanup_root = root.clone();
                let tree = root.join("view");
                let snapshot = workspace::Snapshot::open(
                    grant,
                    &tree,
                    stop,
                    std::time::Instant::now() + std::time::Duration::from_secs(10),
                )?;
                if mode == Mode::Edit {
                    std::fs::write(tree.join("root-0/Comments.md"), "Proposed comment.\n")?;
                }
                let _ = events.send(Event::Activity("Native workspace · Read finished".into()));
                Ok(workspace::NativeOutput {
                    snapshot,
                    answer: "Fixture answer.".into(),
                    quotes: vec![],
                    mode,
                    cleanup: None,
                    hold: Some(Box::new(FixtureHold(cleanup_root))),
                    deadline: std::time::Instant::now() + std::time::Duration::from_secs(10),
                })
            },
            |_| Ok(()),
        )
    }

    #[cfg(target_os = "linux")]
    struct FixtureHold(std::path::PathBuf);
    #[cfg(target_os = "linux")]
    impl Drop for FixtureHold {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[cfg(target_os = "linux")]
    fn with_fixture_host(
        edit: bool,
        run: impl FnOnce(
            &crate::workspaces::ActiveWorkspace,
            &crate::workspace::context::history::HistoryStore,
            &std::path::Path,
        ),
    ) {
        use crate::{
            workspace::context::history::HistoryStore,
            workspaces::{ActiveWorkspace, SavedWorkspace},
        };
        force_runner(Some(true));
        register_test_connector(
            Some(fixture_declaration(Provider::Offline)),
            Some(Box::new(fixture_start)),
        );
        let root = super::super::workspace::private_dir("offish-fixture-host").unwrap();
        let saved = root.join("saved");
        std::fs::create_dir(&saved).unwrap();
        std::fs::write(saved.join("Contract.md"), "Notice period is 41 days.\n").unwrap();
        let workspace = ActiveWorkspace::open(
            SavedWorkspace {
                id: 1,
                roots: vec![saved.clone()],
                custom_name: None,
                retired_root_ids: Default::default(),
                open_documents: vec![],
                active_document: None,
            },
            &root.join("recovery"),
        );
        let history = HistoryStore::new(&root.join("chat"), &workspace).unwrap();
        run(&workspace, &history, &saved);
        register_test_connector(None, None);
        force_runner(None);
        let _ = std::fs::remove_dir_all(&root);
        let _ = edit;
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn registered_fixture_sends_through_ordinary_dispatch_and_review() {
        use super::super::{Conversation, Request, Staged, Update};
        with_fixture_host(true, |workspace, history, saved| {
            let mut chat = Conversation::default();
            let request: Request = serde_json::from_value(serde_json::json!({
                "provider":"offline","mode":"edit","prompt":"Write comments","mentions":[]
            }))
            .unwrap();
            let accounts =
                super::super::codex::auth::AccountStore::new(saved.parent().unwrap().join("codex"));
            let cursor = cursor::auth::AccountStore::new(saved.parent().unwrap().join("cursor"));
            FIXTURE_PREPARED.store(false, std::sync::atomic::Ordering::Release);
            FIXTURE_VALIDATED.store(false, std::sync::atomic::Ordering::Release);
            let message = chat
                .send_workspace_turn(workspace, &[], request, history, &accounts, &cursor)
                .unwrap();
            assert!(FIXTURE_PREPARED.load(std::sync::atomic::Ordering::Acquire));
            assert!(FIXTURE_VALIDATED.load(std::sync::atomic::Ordering::Acquire));
            assert!(message.id.starts_with("ws-"));
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            let staged = loop {
                assert!(std::time::Instant::now() < deadline);
                match chat.poll(&message.id, workspace, &[], history).unwrap() {
                    Update::Waiting => std::thread::sleep(std::time::Duration::from_millis(10)),
                    Update::Delta { .. } => {}
                    Update::Done { staged, .. } => break staged,
                    Update::Failed { error, .. } => panic!("{error}"),
                    _ => panic!("unexpected chat state"),
                }
            };
            assert!(!saved.join("Comments.md").exists());
            assert!(
                matches!(staged, Some(Staged::Create { text, .. }) if text == "Proposed comment.\n")
            );
            chat.resolve_creation(&message.id, false, workspace, &[])
                .unwrap();
            assert!(!saved.join("Comments.md").exists());
        });
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn native_route_is_revalidated_before_dispatch() {
        use super::super::{Conversation, Request};
        with_fixture_host(false, |workspace, history, saved| {
            let mut chat = Conversation::default();
            let mut request: Request = serde_json::from_value(serde_json::json!({
                "provider":"offline","mode":"ask","prompt":"Read","mentions":[]
            }))
            .unwrap();
            request.configure_workspace();
            let prepared = chat
                .prepare_in_chat_with_policy(
                    workspace,
                    &[],
                    request,
                    history,
                    None,
                    true,
                    Some("fixture"),
                )
                .unwrap();
            force_runner(Some(false));
            let error = match chat.approve(&prepared.id, workspace, &[], history) {
                Err(error) => error.to_string(),
                Ok(_) => panic!("dispatch should fail after the route changes"),
            };
            assert!(error.contains("route changed"), "{error}");
            let _ = saved;
        });
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn registered_fixture_cancel_holds_lease_until_cleanup() {
        use super::super::{Conversation, Request, Update};
        register_test_connector(
            Some(fixture_declaration(Provider::Offline)),
            Some(Box::new(|context| {
                let research = context.research.clone();
                super::super::workspace::spawn_native(
                    research,
                    "Fixture native workspace stopped.",
                    |grant, _events, stop| {
                        let root = super::super::workspace::private_dir("offish-fixture-cancel")?;
                        let hold = FixtureHold(root.clone());
                        *CANCEL_DIR.lock().unwrap() = Some(root.clone());
                        let tree = root.join("view");
                        let deadline =
                            std::time::Instant::now() + std::time::Duration::from_secs(10);
                        let snapshot =
                            super::super::workspace::Snapshot::open(grant, &tree, stop, deadline)?;
                        CANCEL_READY.store(true, std::sync::atomic::Ordering::Release);
                        while !stop.load(std::sync::atomic::Ordering::Acquire) {
                            std::thread::sleep(std::time::Duration::from_millis(10));
                        }
                        let _ = snapshot;
                        drop(hold);
                        Err(std::io::Error::other("cancelled"))
                    },
                    |_| Ok(()),
                )
            })),
        );
        force_runner(Some(true));
        CANCEL_READY.store(false, std::sync::atomic::Ordering::Release);
        *CANCEL_DIR.lock().unwrap() = None;
        let root = super::super::workspace::private_dir("offish-fixture-cancel-host").unwrap();
        let saved = root.join("saved");
        std::fs::create_dir(&saved).unwrap();
        std::fs::write(saved.join("Contract.md"), "Saved.\n").unwrap();
        let workspace = crate::workspaces::ActiveWorkspace::open(
            crate::workspaces::SavedWorkspace {
                id: 1,
                roots: vec![saved.clone()],
                custom_name: None,
                retired_root_ids: Default::default(),
                open_documents: vec![],
                active_document: None,
            },
            &root.join("recovery"),
        );
        let history =
            crate::workspace::context::history::HistoryStore::new(&root.join("chat"), &workspace)
                .unwrap();
        let mut chat = Conversation::default();
        let request: Request = serde_json::from_value(serde_json::json!({
            "provider":"offline","mode":"edit","prompt":"Write comments","mentions":[]
        }))
        .unwrap();
        let accounts = super::super::codex::auth::AccountStore::new(root.join("codex"));
        let cursor_accounts = cursor::auth::AccountStore::new(root.join("cursor"));
        let message = chat
            .send_workspace_turn(
                &workspace,
                &[],
                request,
                &history,
                &accounts,
                &cursor_accounts,
            )
            .unwrap();
        let ready_deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while !CANCEL_READY.load(std::sync::atomic::Ordering::Acquire) {
            assert!(std::time::Instant::now() < ready_deadline);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(history.acquire_turn_lease().is_err());
        let private = CANCEL_DIR.lock().unwrap().clone().unwrap();
        assert!(private.join("view").exists());
        chat.cancel(&message.id, &history).unwrap();
        assert!(!saved.join("Comments.md").exists());
        assert!(!private.exists());
        match chat.poll(&message.id, &workspace, &[], &history) {
            Ok(Update::Failed { .. } | Update::Revoked) | Err(_) => {}
            Ok(_) => panic!("cancelled turn published a result"),
        }
        assert!(history.acquire_turn_lease().is_ok());
        register_test_connector(None, None);
        force_runner(None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn dedicated_route_prepares_and_dispatches() {
        use super::super::{Conversation, Event, Request, Update};
        use crate::workspace::context::history::HistoryStore;
        register_test_connector(
            Some(Declaration {
                driver: Provider::Codex,
                native_workspace: true,
                isolated_commands: true,
                mediated_research: true,
                requires_verified_account: true,
                allows_turn_only: false,
                workspace_key: Some("codex-workspace-v1"),
            }),
            Some(Box::new(|_context| {
                Box::new([Event::Text("Dedicated answer.".into()), Event::Complete].into_iter())
            })),
        );
        let root = super::super::workspace::private_dir("offish-dedicated-route").unwrap();
        let saved = root.join("saved");
        std::fs::create_dir(&saved).unwrap();
        std::fs::write(saved.join("Contract.md"), "Saved.\n").unwrap();
        let workspace = crate::workspaces::ActiveWorkspace::open(
            crate::workspaces::SavedWorkspace {
                id: 1,
                roots: vec![saved],
                custom_name: None,
                retired_root_ids: Default::default(),
                open_documents: vec![],
                active_document: None,
            },
            &root.join("recovery"),
        );
        let history = HistoryStore::new(&root.join("chat"), &workspace).unwrap();
        let mut chat = Conversation::default();
        let request: Request = serde_json::from_value(serde_json::json!({
            "provider":"codex","mode":"ask","prompt":"Read the contract","mentions":[]
        }))
        .unwrap();
        let prepared = chat
            .prepare_in_chat_with_policy(
                &workspace,
                &[],
                request,
                &history,
                None,
                true,
                Some("fixture"),
            )
            .unwrap();
        assert_eq!(prepared.workspace_route, WorkspaceRoute::Dedicated);
        assert!(!prepared.id.starts_with("ws-"));
        let accounts = super::super::codex::auth::AccountStore::new(root.join("codex"));
        chat.approve_with_fixture_access(
            &prepared.id,
            &workspace,
            &[],
            &history,
            Some(&accounts),
            None,
            None,
        )
        .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            assert!(std::time::Instant::now() < deadline);
            match chat.poll(&prepared.id, &workspace, &[], &history).unwrap() {
                Update::Waiting => std::thread::sleep(std::time::Duration::from_millis(5)),
                Update::Delta { .. } => {}
                Update::Done { message, staged } => {
                    assert_eq!(message.answer, "Dedicated answer.");
                    assert!(staged.is_none());
                    break;
                }
                _ => panic!("unexpected dedicated dispatch"),
            }
        }
        register_test_connector(None, None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(test)]
    fn portable_dir(prefix: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!(
            "{prefix}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        root
    }

    #[test]
    fn account_switch_stops_codex_and_opencode_before_dispatch() {
        use super::super::{Conversation, Request};
        for driver in [Provider::Codex, Provider::Opencode] {
            if driver == Provider::Opencode && !cfg!(target_os = "linux") {
                continue;
            }
            #[cfg(target_os = "linux")]
            let opencode =
                (driver == Provider::Opencode).then(super::super::acp::AccountFixture::install);
            let subject = if driver == Provider::Codex {
                force_codex_subject(Some("first"));
                "first"
            } else {
                "zen:public"
            };
            let root = portable_dir("offish-account-switch");
            let saved = root.join("saved");
            std::fs::create_dir(&saved).unwrap();
            std::fs::write(saved.join("Contract.md"), "Saved.\n").unwrap();
            let workspace = crate::workspaces::ActiveWorkspace::open(
                crate::workspaces::SavedWorkspace {
                    id: 1,
                    roots: vec![saved],
                    custom_name: None,
                    retired_root_ids: Default::default(),
                    open_documents: vec![],
                    active_document: None,
                },
                &root.join("recovery"),
            );
            let history = HistoryStore::new(&root.join("chat"), &workspace).unwrap();
            let accounts = super::super::codex::auth::AccountStore::new(root.join("codex"));
            let mut chat = Conversation::default();

            #[cfg(target_os = "linux")]
            if let Some(fixture) = &opencode {
                let request = serde_json::from_value(serde_json::json!({
                    "provider":"opencode","settings":{"model":"opencode/fixture"},
                    "mode":"ask","prompt":"Read the approved context","mentions":[]
                }))
                .unwrap();
                let cursor_accounts = cursor::auth::AccountStore::new(root.join("cursor"));
                let message = chat
                    .send_workspace_turn(
                        &workspace,
                        &[],
                        request,
                        &history,
                        &accounts,
                        &cursor_accounts,
                    )
                    .unwrap();
                assert_eq!(
                    completed_answer(&mut chat, &message.id, &workspace, &history),
                    "Synthetic notice."
                );
                assert_eq!(
                    fixture
                        .transport_starts
                        .load(std::sync::atomic::Ordering::Relaxed),
                    1
                );
            }

            let provider = if driver == Provider::Codex {
                "codex"
            } else {
                "opencode"
            };
            let mut switched = serde_json::json!({
                "provider":provider,"mode":"ask","prompt":"Read again","mentions":[]
            });
            if driver == Provider::Opencode {
                switched["settings"] = serde_json::json!({"model":"opencode/fixture"});
            }
            let switched: Request = serde_json::from_value(switched).unwrap();
            let prepared = chat
                .prepare_in_chat_with_policy(
                    &workspace,
                    &[],
                    switched,
                    &history,
                    None,
                    true,
                    Some(subject),
                )
                .unwrap();

            #[cfg(target_os = "linux")]
            if let Some(fixture) = &opencode {
                assert!(
                    prepared
                        .followup
                        .iter()
                        .any(|turn| turn.answer == "Synthetic notice.")
                );
                fixture.set_subject("console:other");
            }
            if driver == Provider::Codex {
                force_codex_subject(Some("second"));
            }
            let error = match chat.approve_with_fixture_access(
                &prepared.id,
                &workspace,
                &[],
                &history,
                Some(&accounts),
                None,
                None,
            ) {
                Err(error) => error.to_string(),
                Ok(_) => panic!("account switch must stop dispatch"),
            };
            assert!(error.contains("account changed"), "{error}");
            assert!(
                history
                    .load()
                    .unwrap()
                    .iter()
                    .all(|message| message.id != prepared.id)
            );
            #[cfg(target_os = "linux")]
            if let Some(fixture) = &opencode {
                assert_eq!(
                    fixture
                        .transport_starts
                        .load(std::sync::atomic::Ordering::Relaxed),
                    1
                );
            }
            force_codex_subject(None);
            let _ = std::fs::remove_dir_all(&root);
        }
    }

    fn completed_answer(
        chat: &mut super::super::Conversation,
        id: &str,
        workspace: &ActiveWorkspace,
        history: &HistoryStore,
    ) -> String {
        use super::super::Update;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            assert!(
                std::time::Instant::now() < deadline,
                "the provider did not finish"
            );
            match chat.poll(id, workspace, &[], history).unwrap() {
                Update::Waiting => std::thread::sleep(std::time::Duration::from_millis(10)),
                Update::Delta { .. } => {}
                Update::Done {
                    message,
                    staged: None,
                } => return message.answer,
                Update::Failed { error, .. } => panic!("{error}"),
                _ => panic!("unexpected chat state"),
            }
        }
    }

    #[test]
    fn registered_fixture_owns_inline_budget_and_session_through_completion() {
        use super::super::Conversation;
        let root = portable_dir("offish-connector-dispatch");
        let saved = root.join("saved");
        std::fs::create_dir(&saved).unwrap();
        let approved = "a".repeat(FixtureSession::ATTACHMENT_BUDGET);
        std::fs::write(saved.join("Approved.md"), &approved).unwrap();
        std::fs::write(saved.join("TooLarge.md"), "b".repeat(approved.len() + 1)).unwrap();
        let workspace = ActiveWorkspace::open(
            crate::workspaces::SavedWorkspace {
                id: 1,
                roots: vec![saved],
                custom_name: None,
                retired_root_ids: Default::default(),
                open_documents: vec![],
                active_document: None,
            },
            &root.join("recovery"),
        );
        let history = HistoryStore::new(&root.join("chat"), &workspace).unwrap();
        force_runner(Some(false));
        register_test_connector(
            Some(fixture_declaration(Provider::Offline)),
            Some(Box::new(move |context| {
                assert_eq!(context.workspace_route, WorkspaceRoute::Mediated);
                assert!(context.state::<FixtureSession>().is_some());
                let [(id, text)] = context.inline_documents.as_slice() else {
                    panic!("expected exactly one inline attachment");
                };
                assert_eq!(text, &approved);
                let grant = context.research.as_ref().unwrap().lock().unwrap();
                assert_eq!(grant.documents.len(), 2);
                assert!(
                    grant.documents.iter().any(|document| document.id == *id
                        && document.source.path == "root-0/Approved.md")
                );
                Box::new([Event::Answer("Fixture answer.".into()), Event::Complete].into_iter())
            })),
        );
        let session = FixtureSession::default();
        TEST_CONNECTOR
            .with(|slot| slot.borrow_mut().as_mut().unwrap().session = Some(session.clone()));
        let request = serde_json::from_value(serde_json::json!({
            "provider":"offline","mode":"ask","prompt":"Read",
            "mentions":[
                {"path":"root-0/TooLarge.md","directory":false},
                {"path":"root-0/Approved.md","directory":false}
            ]
        }))
        .unwrap();
        let accounts = super::super::codex::auth::AccountStore::new(root.join("codex"));
        let cursor = cursor::auth::AccountStore::new(root.join("cursor"));
        let mut chat = Conversation::default();
        let message = chat
            .send_workspace_turn(&workspace, &[], request, &history, &accounts, &cursor)
            .unwrap();
        assert_eq!(
            completed_answer(&mut chat, &message.id, &workspace, &history),
            "Fixture answer."
        );
        assert_eq!(session.phases.load(std::sync::atomic::Ordering::Relaxed), 3);
        register_test_connector(None, None);
        force_runner(None);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn expired_deadline_publishes_nothing() {
        use super::super::{Conversation, Mode, Request, Update, workspace};
        register_test_connector(
            Some(fixture_declaration(Provider::Offline)),
            Some(Box::new(|context| {
                let research = context.research.clone();
                let mode = context.mode;
                workspace::spawn_native(
                    research,
                    "Fixture native workspace stopped.",
                    move |grant, _events, stop| {
                        let root = workspace::private_dir("offish-deadline")?;
                        let hold = FixtureHold(root.clone());
                        let tree = root.join("view");
                        let deadline =
                            std::time::Instant::now() + std::time::Duration::from_millis(40);
                        let snapshot = workspace::Snapshot::open(grant, &tree, stop, deadline)?;
                        if mode == Mode::Edit {
                            std::fs::write(tree.join("root-0/Comments.md"), "late\n")?;
                        }
                        while std::time::Instant::now() < deadline {
                            std::thread::sleep(std::time::Duration::from_millis(5));
                        }
                        std::thread::sleep(std::time::Duration::from_millis(5));
                        Ok(workspace::NativeOutput {
                            snapshot,
                            answer: "late".into(),
                            quotes: vec![],
                            mode,
                            cleanup: None,
                            hold: Some(Box::new(hold)),
                            deadline,
                        })
                    },
                    |_| Ok(()),
                )
            })),
        );
        force_runner(Some(true));
        let root = workspace::private_dir("offish-deadline-host").unwrap();
        let saved = root.join("saved");
        std::fs::create_dir(&saved).unwrap();
        std::fs::write(saved.join("Contract.md"), "Saved.\n").unwrap();
        let workspace = crate::workspaces::ActiveWorkspace::open(
            crate::workspaces::SavedWorkspace {
                id: 1,
                roots: vec![saved.clone()],
                custom_name: None,
                retired_root_ids: Default::default(),
                open_documents: vec![],
                active_document: None,
            },
            &root.join("recovery"),
        );
        let history =
            crate::workspace::context::history::HistoryStore::new(&root.join("chat"), &workspace)
                .unwrap();
        let mut chat = Conversation::default();
        let request: Request = serde_json::from_value(serde_json::json!({
            "provider":"offline","mode":"edit","prompt":"Write comments","mentions":[]
        }))
        .unwrap();
        let accounts = super::super::codex::auth::AccountStore::new(root.join("codex"));
        let cursor = cursor::auth::AccountStore::new(root.join("cursor"));
        let message = chat
            .send_workspace_turn(&workspace, &[], request, &history, &accounts, &cursor)
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            assert!(std::time::Instant::now() < deadline);
            match chat.poll(&message.id, &workspace, &[], &history).unwrap() {
                Update::Waiting => std::thread::sleep(std::time::Duration::from_millis(5)),
                Update::Failed { .. } => break,
                Update::Done { staged, .. } => {
                    panic!("expired deadline staged proposal={}", staged.is_some())
                }
                _ => {}
            }
        }
        assert!(!saved.join("Comments.md").exists());
        register_test_connector(None, None);
        force_runner(None);
        let _ = std::fs::remove_dir_all(&root);
    }
}
