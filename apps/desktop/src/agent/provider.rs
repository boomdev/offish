//! A model selection belongs to a configured driver, not to the session key.
use super::Provider;
use serde::{Deserialize, Serialize};

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Settings {
    // Set by the host only for ordinary native workspace turns.
    #[serde(skip)]
    pub(crate) workspace_tools: bool,
    pub(crate) model: Option<String>,
    pub(crate) effort: Option<String>,
    pub(crate) fast: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
pub(crate) struct Instance<'a> {
    pub driver: Provider,
    pub subject: Option<&'a str>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct ModelIdentity<'a> {
    pub instance: Instance<'a>,
    pub id: Option<&'a str>,
}

#[derive(Clone, Copy, Serialize)]
pub(crate) struct Route<'a> {
    pub instance: Instance<'a>,
    native: bool,
}

impl<'a> Instance<'a> {
    pub fn new(driver: Provider, subject: Option<&'a str>) -> Self {
        Self { driver, subject }
    }
    pub fn model(self, settings: &'a Settings) -> ModelIdentity<'a> {
        ModelIdentity {
            instance: self,
            id: settings.model.as_deref(),
        }
    }
    pub fn route(self, workspace: bool) -> Route<'a> {
        let native = match self.driver {
            Provider::Codex => {
                workspace
                    && self.subject.is_some()
                    && std::env::var("OFFISH_DISABLE_CODEX_NATIVE_SESSIONS").as_deref() != Ok("1")
            }
            Provider::Cursor => {
                std::env::var("OFFISH_DISABLE_CURSOR_NATIVE_SESSIONS").as_deref() != Ok("1")
            }
            Provider::Offline | Provider::Opencode => false,
        };
        Route {
            instance: self,
            native,
        }
    }
}
impl ModelIdentity<'_> {
    pub fn validate(self, settings: &Settings) -> std::io::Result<()> {
        let caps = Capabilities::for_driver(self.instance.driver);
        let invalid = |value: &str, max: usize| {
            value.trim().is_empty() || value.len() > max || value.chars().any(char::is_control)
        };
        if self
            .id
            .is_some_and(|id| !caps.model_selection || invalid(id, 128))
            || settings
                .effort
                .as_deref()
                .is_some_and(|e| !caps.effort || invalid(e, 64))
            || settings.fast && !caps.fast
            || self.id.is_none() && (settings.effort.is_some() || settings.fast)
        {
            return Err(std::io::Error::other(
                "Unsupported model settings. Refresh the model list and choose available options.",
            ));
        }
        Ok(())
    }
}

impl Route<'_> {
    pub fn cursor_fallback(self) -> bool {
        self.instance.driver == Provider::Cursor && !self.native
    }
    pub fn codex_binding(self) -> Option<String> {
        self.instance
            .subject
            .filter(|_| self.instance.driver == Provider::Codex && self.native)
            .map(|s| format!("native:{s}"))
    }
    // Preserve unambiguous deployed context hashes. Never import a prefixed
    // transcript into a raw subject or a turn-only Cursor account.
    pub fn legacy_subject(self) -> Option<String> {
        self.codex_binding()
            .or_else(|| self.instance.subject.map(str::to_owned))
    }
    pub fn needs_namespace(self) -> bool {
        self.cursor_fallback()
            || (self.instance.driver == Provider::Codex
                && !self.native
                && self
                    .instance
                    .subject
                    .is_some_and(|s| s.starts_with("native:")))
            || (self.instance.driver == Provider::Cursor
                && self
                    .instance
                    .subject
                    .is_some_and(|s| s.starts_with("cursor-turn-only:")))
    }
}

// A successful login or a provider's advertised shell is insufficient.
// Only a runner qualified for this build can advertise native workspace tools.
#[derive(Serialize, Default)]
pub(crate) struct WorkspaceTools {
    pub native_reads: bool,
    pub private_writes: bool,
    pub isolated_commands: bool,
    pub native_events: bool,
    pub native_resume: bool,
}

impl WorkspaceTools {
    fn for_driver(driver: Provider) -> Self {
        if !matches!(driver, Provider::Codex | Provider::Cursor) || !cfg!(target_os = "linux") {
            return Self::default();
        }
        Self {
            native_reads: true,
            private_writes: true,
            isolated_commands: driver == Provider::Codex,
            native_events: true,
            native_resume: false,
        }
    }
}

/// Describes the maximum supported surface. A grant can only narrow it.
#[derive(Serialize)]
pub(crate) struct Capabilities {
    pub driver: Provider,
    pub tools: &'static [&'static str],
    pub workspace: WorkspaceTools,
    pub model_selection: bool,
    pub effort: bool,
    pub fast: bool,
    pub image_input: bool,
    pub context_reporting: bool,
    pub streaming: bool,
    pub cancellation: bool,
    pub resume: bool,
    pub branching: bool,
    pub steering: bool,
}

const RESEARCH: &[&str] = &[
    "search_text",
    "read_excerpt",
    "read_document",
    "document_outline",
    "read_section",
    "lookup_reference",
];

impl Capabilities {
    pub fn for_driver(driver: Provider) -> Self {
        let cloud = matches!(driver, Provider::Codex | Provider::Cursor);
        let codex = driver == Provider::Codex;
        Self {
            driver,
            workspace: WorkspaceTools::for_driver(driver),
            tools: if cloud || driver == Provider::Opencode {
                RESEARCH
            } else {
                &[]
            },
            model_selection: cloud || driver == Provider::Opencode,
            effort: codex,
            fast: codex,
            image_input: codex && cfg!(target_os = "linux"),
            context_reporting: codex || driver == Provider::Opencode,
            streaming: cloud,
            cancellation: cloud || driver == Provider::Opencode,
            resume: cloud,
            branching: false,
            steering: false,
        }
    }
}

#[derive(Serialize)]
pub struct ModelChoice {
    pub(crate) model: String,
    pub(crate) name: String,
    pub(crate) efforts: Vec<String>,
    pub(crate) default_effort: Option<String>,
    pub(crate) fast: bool,
    pub(crate) image_input: bool,
    #[serde(skip)]
    pub(crate) fast_tier: Option<String>,
}

#[derive(Serialize)]
pub struct ModelCatalog {
    pub(crate) models: Vec<ModelChoice>,
    account_specific: bool,
    capabilities: Capabilities,
}

impl ModelCatalog {
    pub(crate) fn new(
        driver: Provider,
        mut models: Vec<ModelChoice>,
        account_specific: bool,
    ) -> Self {
        let capabilities = Capabilities::for_driver(driver);
        if !capabilities.model_selection {
            models.clear()
        }
        for model in &mut models {
            if !capabilities.effort {
                model.efforts.clear();
                model.default_effort = None;
            }
            model.fast &= capabilities.fast && model.fast_tier.is_some();
            if !model.fast {
                model.fast_tier = None
            }
            model.image_input &= capabilities.image_input;
        }
        Self {
            models,
            account_specific,
            capabilities,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn model_and_route_collisions() {
        let a = Instance::new(Provider::Codex, Some("a"));
        let settings = Settings {
            model: Some("same".into()),
            ..Settings::default()
        };
        for other in [
            Instance::new(Provider::Cursor, Some("a")),
            Instance::new(Provider::Codex, Some("b")),
            Instance::new(Provider::Codex, None),
        ] {
            assert!(a.model(&settings) != other.model(&settings));
        }
        assert!(a.model(&settings) != a.model(&Settings::default()));
        let native = Route {
            instance: a,
            native: true,
        };
        let raw = Route {
            instance: Instance::new(Provider::Codex, Some("native:a")),
            native: false,
        };
        assert_eq!(native.legacy_subject(), raw.legacy_subject());
        assert!(!native.needs_namespace() && raw.needs_namespace());
    }
}

#[test]
fn capability_defaults_and_catalog_limits() {
    use serde_json::json;
    let choice = || ModelChoice {
        model: "same".into(),
        name: "Sample".into(),
        efforts: vec!["high".into()],
        default_effort: Some("high".into()),
        fast: true,
        image_input: true,
        fast_tier: Some("priority".into()),
    };
    for driver in [
        Provider::Offline,
        Provider::Cursor,
        Provider::Codex,
        Provider::Opencode,
    ] {
        let catalog = ModelCatalog::new(driver, vec![choice()], true);
        let wire = serde_json::to_value(&catalog).unwrap();
        let caps = &wire["capabilities"];
        let cloud = driver != Provider::Offline;
        assert_eq!(
            caps["context_reporting"],
            matches!(driver, Provider::Codex | Provider::Opencode)
        );
        let filesystem =
            cfg!(target_os = "linux") && matches!(driver, Provider::Codex | Provider::Cursor);
        for key in ["native_reads", "private_writes", "native_events"] {
            assert_eq!(caps["workspace"][key], filesystem);
        }
        assert_eq!(
            caps["workspace"]["isolated_commands"],
            filesystem && driver == Provider::Codex
        );
        assert_eq!(caps["workspace"]["native_resume"], false);
        for key in ["branching", "steering", "unknown"] {
            assert!(!caps[key].as_bool().unwrap_or(false));
        }
        for key in ["streaming", "resume"] {
            assert_eq!(caps[key], cloud && driver != Provider::Opencode);
        }
        for key in ["cancellation", "model_selection"] {
            assert_eq!(caps[key], cloud);
        }
        assert_eq!(
            caps["tools"]
                .as_array()
                .unwrap()
                .contains(&json!("read_section")),
            cloud
        );
        assert!(!caps["tools"].as_array().unwrap().contains(&json!("shell")));
        if cloud {
            let m = &wire["models"][0];
            assert!(m.get("fast_tier").is_none());
            assert_eq!(m["fast"], driver == Provider::Codex);
            assert_eq!(
                m["efforts"].as_array().unwrap().len(),
                usize::from(driver == Provider::Codex)
            );
            assert_eq!(
                m["image_input"],
                driver == Provider::Codex && cfg!(target_os = "linux")
            );
        } else {
            assert!(catalog.models.is_empty())
        }
    }
    assert!(serde_json::from_value::<Provider>(json!("unknown")).is_err());
}

#[test]
fn rejects_unsupported_options_before_dispatch() {
    let check = |driver, model: Option<&str>, effort: Option<&str>, fast| {
        let s = Settings {
            model: model.map(String::from),
            effort: effort.map(String::from),
            fast,
            workspace_tools: false,
        };
        Instance::new(driver, None).model(&s).validate(&s)
    };
    assert!(check(Provider::Offline, Some("x"), None, false).is_err());
    assert!(check(Provider::Codex, None, Some("high"), false).is_err());
    assert!(check(Provider::Codex, Some("x"), None, true).is_ok());
    assert!(check(Provider::Cursor, Some("x"), Some("high"), false).is_err());
    assert!(check(Provider::Cursor, Some("x"), None, true).is_err());
    assert!(check(Provider::Cursor, Some("x"), None, false).is_ok());
    assert!(check(Provider::Cursor, None, None, false).is_ok());
    assert!(check(Provider::Codex, Some("x\n"), None, false).is_err());
}
