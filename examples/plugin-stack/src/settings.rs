use kxed::{ConfigError, ConfigSection};

#[derive(kxed::serde::Deserialize)]
#[serde(crate = "kxed::serde", deny_unknown_fields)]
pub struct AppConfig {
    pub name: String,
    pub resources: ResourceMode,
    pub demo_token_issuer: bool,
}

#[derive(Clone, Copy, Debug, kxed::serde::Deserialize, PartialEq, Eq)]
#[serde(crate = "kxed::serde", rename_all = "snake_case")]
pub enum ResourceMode {
    Local,
    External,
}

impl ResourceMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::External => "external",
        }
    }
}

impl ConfigSection for AppConfig {
    const NAMESPACE: &'static str = "app";

    fn defaults() -> kxed::serde_json::Value {
        kxed::serde_json::json!({
            "name": "kxed plugin stack",
            "resources": "local",
            "demo_token_issuer": false
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        if self.name.trim().is_empty() || self.name.len() > 100 {
            return Err(ConfigError::Section {
                namespace: Self::NAMESPACE,
                message: "name must contain between 1 and 100 bytes".into(),
            });
        }
        Ok(())
    }
}
