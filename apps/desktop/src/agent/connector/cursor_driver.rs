use super::*;

pub(super) struct CursorConnector;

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

impl Connector for CursorConnector {
    fn models(&self, stores: Stores<'_>) -> io::Result<crate::agent::provider::ModelCatalog> {
        cursor::models(
            stores
                .cursor
                .ok_or_else(|| io::Error::other("Cursor sign-in is unavailable."))?,
        )
    }
    fn requires_saved_chat(&self) -> bool {
        true
    }
    fn research_summary(
        &self,
        grant: &crate::workspace::research::Grant,
        filesystem: bool,
    ) -> String {
        if filesystem {
            format!(
                "Cursor can search and read eligible saved Markdown and text in a private copy of {}. Changes require review in Offish. Destination: Cursor using your Cursor account.",
                grant.label
            )
        } else {
            let choice = if grant.find_target {
                " Cursor may choose one saved Markdown file inside this scope."
            } else {
                ""
            };
            format!(
                "Cursor may receive explicitly attached files and excerpts it chooses from {} for this turn.{choice} Destination: Cursor using your Cursor account.",
                grant.label
            )
        }
    }

    fn declaration(&self) -> Declaration {
        Declaration {
            driver: Provider::Cursor,
            runner_qualified: cfg!(target_os = "linux"),
            features: Features {
                models: true,
                streaming: true,
                cancellation: true,
                session: SessionPolicy::SavedChat("OFFISH_DISABLE_CURSOR_NATIVE_SESSIONS"),
                ..Features::default()
            },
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
        prepared: &crate::agent::Prepared,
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
    fn allows_inline_documents(&self, mode: crate::agent::Mode, creating: bool) -> bool {
        (mode == crate::agent::Mode::Ask || creating) && cursor::inline_enabled()
    }
    fn attachment_budget(&self, prepared: &crate::agent::Prepared) -> usize {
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
