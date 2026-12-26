use super::*;

pub(super) struct OfflineConnector;

impl Connector for OfflineConnector {
    fn research_summary(
        &self,
        grant: &crate::workspace::research::Grant,
        _filesystem: bool,
    ) -> String {
        format!(
            "The offline test provider does not search the workspace or receive excerpts. Scope: {}.",
            grant.label
        )
    }

    fn declaration(&self) -> Declaration {
        Declaration {
            driver: Provider::Offline,
            runner_qualified: false,
            features: Features::default(),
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
            adapter: Box::new(crate::agent::Fixture),
        })
    }
    fn current_subject(&self, _stores: Stores<'_>) -> io::Result<Option<String>> {
        Ok(None)
    }
    fn revalidate_account(&self, _prepared: Option<&str>, _stores: Stores<'_>) -> io::Result<()> {
        Ok(())
    }
}
