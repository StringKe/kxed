use kxed::{ConfigError, ConfigSection};

#[derive(kxed::prelude::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppConfig {
    pub name: String,
    pub demo_token_issuer: bool,
}

kxed::config_section!(AppConfig);

impl ConfigSection for AppConfig {
    const NAMESPACE: &'static str = "app";

    fn defaults() -> kxed::serde_json::Value {
        kxed::serde_json::json!({
            "name": "kxed plugin stack",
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
