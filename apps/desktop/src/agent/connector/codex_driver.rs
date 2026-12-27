use super::*;

pub(super) struct CodexConnector;

struct CodexBinding(String);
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
        crate::agent::session_state::remove(&self.0)
    }
}

impl Connector for CodexConnector {
    // App Server retains the initial dynamic tools across thread resumes.
    // Keep the read_sheet-only thread separate from ordinary workspace tools.
    fn ephemeral_turn(&self, prepared: &crate::agent::Prepared) -> bool {
        prepared.is_sheet()
    }
    fn uses_session_fixture(&self) -> bool {
        crate::agent::native::fixture_switch()
    }
    fn models(&self, stores: Stores<'_>) -> io::Result<crate::agent::provider::ModelCatalog> {
        crate::agent::codex::models(
            stores
                .codex
                .ok_or_else(|| io::Error::other("ChatGPT sign-in is unavailable."))?,
        )
    }
    fn research_summary(
        &self,
        grant: &crate::workspace::research::Grant,
        _filesystem: bool,
    ) -> String {
        grant.summary("OpenAI using your ChatGPT plan")
    }

    fn declaration(&self) -> Declaration {
        Declaration {
            driver: Provider::Codex,
            runner_qualified: cfg!(target_os = "linux")
                || cfg!(all(windows, feature = "windows-native-workspace-candidate")),
            features: Features {
                models: true,
                effort: true,
                fast: true,
                image_input: cfg!(target_os = "linux"),
                context_reporting: true,
                streaming: true,
                cancellation: true,
                session: SessionPolicy::BoundWorkspace("OFFISH_DISABLE_CODEX_NATIVE_SESSIONS"),
            },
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
        if self.uses_session_fixture() {
            return Ok(BoundTurn {
                subject: None,
                adapter: Box::new(crate::agent::codex::Codex(store.clone())),
            });
        }
        #[cfg(test)]
        if let Some(subject) = test_codex_subject() {
            let pinned = crate::agent::codex::auth::AccountStore::synthetic(&subject);
            return Ok(BoundTurn {
                subject: Some(subject),
                adapter: Box::new(crate::agent::codex::Codex(pinned)),
            });
        }
        let (pinned, subject) = store.bind_turn()?;
        Ok(BoundTurn {
            subject: Some(subject),
            adapter: Box::new(crate::agent::codex::Codex(pinned)),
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
        prepared: &crate::agent::Prepared,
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
                        crate::agent::session_state::require_document_tool(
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
            crate::agent::session_state::require_document_tool(
                input.history.directory(),
                input.workspace.record.id,
                input.history.chat_id(),
                generation,
            )?;
        }
        Ok(())
    }
    fn allows_inline_documents(&self, _mode: crate::agent::Mode, _creating: bool) -> bool {
        true
    }
    fn attachment_budget(&self, prepared: &crate::agent::Prepared) -> usize {
        if native(prepared.workspace_route) {
            0
        } else {
            crate::agent::codex::MAX_ATTACHMENT_BYTES
        }
    }
    fn lease_dispatch(&self, input: &LeaseInput<'_>) -> io::Result<Dispatch> {
        let prepared = input.prepared;
        let mut research_followup = Vec::new();
        let codex_session = if self.ephemeral_turn(prepared)
            || prepared.pdf_source.is_some()
            || native(prepared.workspace_route)
        {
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
                && prepared.mode == crate::agent::Mode::Ask
                && crate::agent::codex::is_workspace_recheck(&prepared.prompt)
            {
                research_followup = input.history.recent_codex_research_prompts(generation)?;
            }
            let state_dir = crate::agent::session_state::prepare(
                input.history.directory(),
                input.workspace.record.id,
                input.history.chat_id(),
                generation,
                handle.is_some(),
            )?;
            Some(crate::agent::codex::ProductionSession { state_dir, handle })
        } else {
            crate::agent::session_state::clear(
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
            crate::agent::codex::DispatchState {
                session: codex_session,
                research_followup,
            },
            lifecycle,
        ))
    }
}
