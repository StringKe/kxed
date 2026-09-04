use crate::LocalCache;
use kxed_core::{ConfigError, ConfigSection};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

const MAX_EXPIRATION_SECS: u64 = 31_536_000_000;
const MAX_CAPACITY_BYTES: u64 = 1_073_741_824;
const MAX_ENTRIES: u64 = 1_048_576;

#[derive(Clone, Deserialize)]
pub struct CacheConfig {
    pub max_capacity_bytes: u64,
    pub max_entries: u64,
    pub time_to_live_secs: Option<u64>,
    pub time_to_idle_secs: Option<u64>,
    pub allow_process_local_in_cluster: bool,
}

impl ConfigSection for CacheConfig {
    const NAMESPACE: &'static str = "cache";

    fn defaults() -> Value {
        json!({
            "max_capacity_bytes": 67_108_864,
            "max_entries": 65_536,
            "time_to_live_secs": 300,
            "time_to_idle_secs": null,
            "allow_process_local_in_cluster": false
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        validate_range(
            "max_capacity_bytes",
            self.max_capacity_bytes,
            1,
            MAX_CAPACITY_BYTES,
        )?;
        validate_range("max_entries", self.max_entries, 1, MAX_ENTRIES)?;
        validate_optional("time_to_live_secs", self.time_to_live_secs)?;
        validate_optional("time_to_idle_secs", self.time_to_idle_secs)
    }
}

impl CacheConfig {
    pub(crate) fn build_cache(&self) -> LocalCache {
        let minimum_weight = self.max_capacity_bytes.div_ceil(self.max_entries) as u32;
        let mut builder = LocalCache::builder()
            .max_capacity(self.max_capacity_bytes)
            .weigher(move |key, value| {
                let payload =
                    u32::try_from(key.len().saturating_add(value.len())).unwrap_or(u32::MAX);
                payload.max(minimum_weight)
            });
        if let Some(seconds) = self.time_to_live_secs {
            builder = builder.time_to_live(Duration::from_secs(seconds));
        }
        if let Some(seconds) = self.time_to_idle_secs {
            builder = builder.time_to_idle(Duration::from_secs(seconds));
        }
        builder.build()
    }
}

fn validate_range(name: &str, value: u64, min: u64, max: u64) -> Result<(), ConfigError> {
    if (min..=max).contains(&value) {
        Ok(())
    } else {
        Err(section_error(format!(
            "{name} must be between {min} and {max}"
        )))
    }
}

fn validate_optional(name: &str, value: Option<u64>) -> Result<(), ConfigError> {
    if let Some(value) = value {
        if !(1..=MAX_EXPIRATION_SECS).contains(&value) {
            return Err(section_error(format!(
                "{name} must be between 1 and {MAX_EXPIRATION_SECS}"
            )));
        }
    }
    Ok(())
}

fn section_error(message: impl Into<String>) -> ConfigError {
    ConfigError::Section {
        namespace: CacheConfig::NAMESPACE,
        message: message.into(),
    }
}
