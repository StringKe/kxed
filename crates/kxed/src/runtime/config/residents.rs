use super::{config_error, EnabledSection};
use crate::{ConfigError, ConfigSection};
use kxed_resident::{ResidentCallRetry, ResidentSettings};
use std::time::Duration;

/// `residents` namespace 的 typed 配置。字段与上下界见设计文档 §3.4；
/// 越界或跨字段矛盾一律由 [`kxed_resident::ResidentSettings::validate`]
/// fail-closed 拒绝，本节只负责 source precedence 与字段拼接。
#[derive(serde::Deserialize)]
pub(crate) struct ResidentsSection {
    hosting: EnabledSection,
    capacity: CapacitySection,
    #[serde(with = "humantime_serde")]
    call_timeout: Duration,
    #[serde(with = "humantime_serde")]
    activate_timeout: Duration,
    #[serde(with = "humantime_serde")]
    deactivate_timeout: Duration,
    #[serde(with = "humantime_serde")]
    idle_timeout: Duration,
    placement: PlacementSection,
    call_retry: CallRetrySection,
}

#[derive(serde::Deserialize)]
struct CapacitySection {
    instances: usize,
    mailbox: usize,
    mailbox_bytes: usize,
    id_bytes: usize,
}

#[derive(serde::Deserialize)]
struct PlacementSection {
    #[serde(with = "humantime_serde")]
    lease_tick: Duration,
    #[serde(with = "humantime_serde")]
    lease_ttl: Duration,
    #[serde(with = "humantime_serde")]
    claim_grace: Duration,
    #[serde(with = "humantime_serde")]
    release_timeout: Duration,
    max_redirects: usize,
    claim_concurrency: usize,
}

#[derive(serde::Deserialize)]
struct CallRetrySection {
    attempts: u32,
    #[serde(with = "humantime_serde")]
    initial_backoff: Duration,
    #[serde(with = "humantime_serde")]
    max_backoff: Duration,
}

impl ResidentsSection {
    pub(crate) fn settings(&self) -> Result<ResidentSettings, ConfigError> {
        let settings = ResidentSettings {
            hosting_enabled: self.hosting.enabled,
            capacity_instances: self.capacity.instances,
            capacity_mailbox: self.capacity.mailbox,
            capacity_mailbox_bytes: self.capacity.mailbox_bytes,
            capacity_id_bytes: self.capacity.id_bytes,
            call_timeout: self.call_timeout,
            activate_timeout: self.activate_timeout,
            deactivate_timeout: self.deactivate_timeout,
            idle_timeout: self.idle_timeout,
            placement_lease_tick: self.placement.lease_tick,
            placement_lease_ttl: self.placement.lease_ttl,
            placement_claim_grace: self.placement.claim_grace,
            placement_release_timeout: self.placement.release_timeout,
            placement_max_redirects: self.placement.max_redirects,
            placement_claim_concurrency: self.placement.claim_concurrency,
            call_retry: ResidentCallRetry {
                attempts: self.call_retry.attempts,
                initial_backoff: self.call_retry.initial_backoff,
                max_backoff: self.call_retry.max_backoff,
            },
        };
        // `ResidentSettingsError` 的 `Display` 只含字段名，不带任何配置值，
        // 直接转发即满足「错误不回显配置值」。
        settings
            .validate()
            .map_err(|error| config_error(Self::NAMESPACE, error.to_string()))?;
        Ok(settings)
    }
}

impl ConfigSection for ResidentsSection {
    const NAMESPACE: &'static str = "residents";

    fn defaults() -> serde_json::Value {
        let defaults = ResidentSettings::default();
        serde_json::json!({
            "hosting": { "enabled": defaults.hosting_enabled },
            "capacity": {
                "instances": defaults.capacity_instances,
                "mailbox": defaults.capacity_mailbox,
                "mailbox_bytes": defaults.capacity_mailbox_bytes,
                "id_bytes": defaults.capacity_id_bytes
            },
            "call_timeout": "5s",
            "activate_timeout": "5s",
            "deactivate_timeout": "2s",
            "idle_timeout": "5m",
            "placement": {
                "lease_tick": "500ms",
                "lease_ttl": "3s",
                "claim_grace": "1s",
                "release_timeout": "1s",
                "max_redirects": defaults.placement_max_redirects,
                "claim_concurrency": defaults.placement_claim_concurrency
            },
            "call_retry": {
                "attempts": defaults.call_retry.attempts,
                "initial_backoff": "50ms",
                "max_backoff": "400ms"
            }
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        self.settings().map(|_| ())
    }
}
