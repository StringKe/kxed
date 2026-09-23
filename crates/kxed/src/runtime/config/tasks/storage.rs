use crate::{ConfigError, ExposeSecret};
use kxed_task::storage::SqlTaskStoreConfig;
use std::time::Duration;

#[derive(serde::Deserialize)]
pub(super) struct StorageSection {
    #[serde(flatten)]
    pub sql: SqlTaskStoreConfig,
    #[serde(with = "humantime_serde")]
    pub lease_duration: Duration,
    #[serde(with = "humantime_serde")]
    pub poll_interval: Duration,
}

impl StorageSection {
    pub(super) fn validate(&self) -> Result<(), ConfigError> {
        self.sql.validate().map_err(|error| {
            super::config_error(
                "tasks",
                format!("storage configuration is invalid: {error}"),
            )
        })
    }
}

pub(super) fn defaults() -> serde_json::Value {
    let sql = SqlTaskStoreConfig::default();
    serde_json::json!({
        "url": sql.url.expose_secret(),
        "namespace": sql.namespace,
        "max_connections": sql.max_connections,
        "startup_timeout": format!("{}s", sql.startup_timeout.as_secs()),
        "connect_timeout": format!("{}s", sql.connect_timeout.as_secs()),
        "lease_duration": "30s",
        "poll_interval": "100ms"
    })
}
