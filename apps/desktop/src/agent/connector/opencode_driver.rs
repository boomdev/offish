use super::*;

pub(super) struct OpencodeConnector;

impl Connector for OpencodeConnector {
    fn models(&self, _stores: Stores<'_>) -> io::Result<crate::agent::provider::ModelCatalog> {
        #[cfg(target_os = "linux")]
        {
            crate::agent::acp::models()
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "OpenCode currently requires Linux.",
            ))
        }
    }
    fn revalidate_dispatch(
        &self,
        _prepared: &crate::agent::Prepared,
        _workspace: &ActiveWorkspace,
        _history: &HistoryStore,
        _stores: Stores<'_>,
    ) -> io::Result<()> {
        if crate::agent::native::fixture_switch() {
            return Err(io::Error::other("OpenCode is unavailable in fixture mode."));
        }
        Ok(())
    }
    fn validate_workspace(&self, workspace: bool, account: Option<&str>) -> io::Result<()> {
        if !workspace || account.is_none() {
            return Err(io::Error::other("OpenCode requires a workspace chat."));
        }
        Ok(())
    }
    fn validate_settings(&self, _settings: &crate::agent::provider::Settings) -> io::Result<()> {
        #[cfg(target_os = "linux")]
        {
            crate::agent::acp::validate_model(_settings.model.as_deref())
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err(io::Error::other("OpenCode currently requires Linux."))
        }
    }
    fn research_summary(
        &self,
        grant: &crate::workspace::research::Grant,
        _filesystem: bool,
    ) -> String {
        grant.summary("OpenCode Zen")
    }

    fn declaration(&self) -> Declaration {
        Declaration {
            driver: Provider::Opencode,
            runner_qualified: false,
            features: Features {
                models: true,
                streaming: cfg!(target_os = "linux"),
                context_reporting: true,
                cancellation: true,
                ..Features::default()
            },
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
                adapter: Box::new(crate::agent::acp::OpenCode::live(&expected)),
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
            crate::agent::acp::subject().map(Some)
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err(io::Error::other("OpenCode currently requires Linux."))
        }
    }
}
