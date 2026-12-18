//! A model selection belongs to a configured driver, not to the session key.
use super::Provider;
use serde::{Deserialize, Serialize};

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Settings {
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
            Provider::Offline => false,
        };
        Route {
            instance: self,
            native,
        }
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
