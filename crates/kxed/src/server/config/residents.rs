use super::{EnabledSection, config_error};
use kxed_core::{ConfigError, ConfigSection};
use kxed_runtime::resident::{
    ResidentCallRetry, ResidentSettingBound, ResidentSettingRule, ResidentSettings,
    ResidentSettingsError,
};
use std::time::Duration;

/// `residents` namespace 的 typed 配置。字段与上下界见 docs/reference/CONFIGURATION.md「配置键」与 crates/runtime/docs/RESIDENT.md 第 8 节；
/// 越界或跨字段矛盾一律由 [`kxed_runtime::resident::ResidentSettings::validate`] fail-closed 拒绝，本节只负责 source precedence 与字段拼接。
#[derive(serde::Deserialize)]
pub(crate) struct ResidentsConfig {
    hosting: EnabledSection,
    capacity: CapacitySection,
    #[serde(with = "kxed_duration")]
    call_timeout: Duration,
    #[serde(with = "kxed_duration")]
    activate_timeout: Duration,
    /// 未配置时取 2s、`call_timeout` 与停机余量（`9s600ms - call_timeout`）三者中最小者。
    #[serde(default, with = "kxed_duration")]
    deactivate_timeout: Option<Duration>,
    #[serde(with = "kxed_duration")]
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
    #[serde(with = "kxed_duration")]
    lease_renew_interval: Duration,
    #[serde(with = "kxed_duration")]
    lease_duration: Duration,
    #[serde(with = "kxed_duration")]
    claim_grace: Duration,
    #[serde(with = "kxed_duration")]
    release_timeout: Duration,
    max_redirects: usize,
    claim_concurrency: usize,
}

#[derive(serde::Deserialize)]
struct CallRetrySection {
    max_attempts: u32,
    #[serde(with = "kxed_duration")]
    initial_backoff: Duration,
    #[serde(with = "kxed_duration")]
    max_backoff: Duration,
}

impl ResidentsConfig {
    /// 按生效的停机窗口组装并校验配置；短于默认停机窗口时仍按默认基线校对，避免调短 `server.shutdown.timeout` 误伤未启用的 Resident 缺省值。
    pub(crate) fn settings_for_shutdown(
        &self,
        shutdown_window: Duration,
    ) -> Result<ResidentSettings, ConfigError> {
        let window = shutdown_window.max(crate::plugin::PLUGIN_SHUTDOWN_DEADLINE);
        let deactivate_timeout = self.deactivate_timeout.unwrap_or_else(|| {
            DEFAULT_DEACTIVATE_TIMEOUT
                .min(self.call_timeout)
                .min(shutdown_limit(window).saturating_sub(self.call_timeout))
        });
        let settings = self.build_settings(deactivate_timeout);
        settings
            .validate()
            .map_err(|error| config_error(Self::NAMESPACE, describe(error)))?;
        validate_shutdown_window(&settings, window)?;
        Ok(settings)
    }

    fn build_settings(&self, deactivate_timeout: Duration) -> ResidentSettings {
        ResidentSettings {
            hosting_enabled: self.hosting.enabled,
            capacity_instances: self.capacity.instances,
            capacity_mailbox: self.capacity.mailbox,
            capacity_mailbox_bytes: self.capacity.mailbox_bytes,
            capacity_id_bytes: self.capacity.id_bytes,
            call_timeout: self.call_timeout,
            activate_timeout: self.activate_timeout,
            deactivate_timeout,
            idle_timeout: self.idle_timeout,
            placement_lease_renew_interval: self.placement.lease_renew_interval,
            placement_lease_duration: self.placement.lease_duration,
            placement_claim_grace: self.placement.claim_grace,
            placement_release_timeout: self.placement.release_timeout,
            placement_max_redirects: self.placement.max_redirects,
            placement_claim_concurrency: self.placement.claim_concurrency,
            call_retry: ResidentCallRetry {
                max_attempts: self.call_retry.max_attempts,
                initial_backoff: self.call_retry.initial_backoff,
                max_backoff: self.call_retry.max_backoff,
            },
        }
    }
}

/// drain 里在途 handle 跑满 `call_timeout` 才轮到 `deactivate`，两段之外还要给调度余量与 abort 后的 join 各留一成停机窗口；超出时 `deactivate` 必然被截断，实体状态来不及写回。
fn validate_shutdown_window(
    settings: &ResidentSettings,
    window: Duration,
) -> Result<(), ConfigError> {
    let limit = shutdown_limit(window);
    if settings
        .call_timeout
        .saturating_add(settings.deactivate_timeout)
        <= limit
    {
        return Ok(());
    }
    Err(config_error(
        ResidentsConfig::NAMESPACE,
        format!(
            "residents.call_timeout + residents.deactivate_timeout must not exceed {} so that deactivate finishes within the {} shutdown window",
            format_duration(limit),
            format_duration(window),
        ),
    ))
}

const SHUTDOWN_RESERVE_DIVISOR: u32 = 10;
const DEFAULT_DEACTIVATE_TIMEOUT: Duration = Duration::from_secs(2);

fn shutdown_limit(window: Duration) -> Duration {
    window.saturating_sub(window / SHUTDOWN_RESERVE_DIVISOR * 2)
}

fn describe(error: ResidentSettingsError) -> String {
    let field = public_key(error.field);
    match error.rule {
        ResidentSettingRule::Range { min, max } => {
            format!("{field} must be between {} and {}", bound(min), bound(max))
        }
        ResidentSettingRule::NotAbove(other) => {
            format!("{field} must not exceed {}", public_key(other))
        }
        ResidentSettingRule::Below(other) => format!("{field} must be below {}", public_key(other)),
        ResidentSettingRule::NotBelow(other) => {
            format!("{field} must be at least {}", public_key(other))
        }
        ResidentSettingRule::AtLeastFourTimes(other) => {
            format!("{field} must be at least 4 times {}", public_key(other))
        }
        ResidentSettingRule::HandshakeSkipCoverage => HANDSHAKE_SKIP_COVERAGE.to_owned(),
        _ => error.to_string(),
    }
}

const HANDSHAKE_SKIP_COVERAGE: &str = "residents.placement.claim_grace: when residents.placement.lease_duration + claim_grace reaches the no-handshake bound, the sweep reach for residents.capacity.instances plus residents.call_timeout plus residents.deactivate_timeout must end before the claim span; lower one of them or shorten claim_grace";

fn bound(bound: ResidentSettingBound) -> String {
    match bound {
        ResidentSettingBound::Count(count) => count.to_string(),
        ResidentSettingBound::Duration(duration) => format_duration(duration),
    }
}

fn format_duration(duration: Duration) -> String {
    kxed_duration::format_duration(duration).to_string()
}

fn public_key(field: &'static str) -> &'static str {
    match field {
        "capacity_instances" => "residents.capacity.instances",
        "capacity_mailbox" => "residents.capacity.mailbox",
        "capacity_mailbox_bytes" => "residents.capacity.mailbox_bytes",
        "capacity_id_bytes" => "residents.capacity.id_bytes",
        "call_timeout" => "residents.call_timeout",
        "activate_timeout" => "residents.activate_timeout",
        "deactivate_timeout" => "residents.deactivate_timeout",
        "idle_timeout" => "residents.idle_timeout",
        "placement_lease_renew_interval" => "residents.placement.lease_renew_interval",
        "placement_lease_duration" => "residents.placement.lease_duration",
        "placement_claim_grace" => "residents.placement.claim_grace",
        "placement_release_timeout" => "residents.placement.release_timeout",
        "placement_max_redirects" => "residents.placement.max_redirects",
        "placement_claim_concurrency" => "residents.placement.claim_concurrency",
        "call_retry_max_attempts" => "residents.call_retry.max_attempts",
        "call_retry_initial_backoff" => "residents.call_retry.initial_backoff",
        "call_retry_max_backoff" => "residents.call_retry.max_backoff",
        "claim_span" => {
            "the claim span (derived from residents.placement.lease_renew_interval, lease_duration and claim_grace)"
        }
        other => other,
    }
}

// 接管门控按本机取值推算前任的租约、degraded 发布延迟与停用时限；`deactivate_timeout` 缺省由推导得出，省略与显式写出缺省值的指纹不同，不登记。
kxed_core::config_section!(
    ResidentsConfig,
    cluster_consistent = [
        "placement.lease_renew_interval",
        "placement.lease_duration",
        "placement.claim_grace",
        "placement.release_timeout",
        "placement.max_redirects",
        "placement.claim_concurrency",
        "call_timeout",
        "capacity.instances",
    ]
);

impl ConfigSection for ResidentsConfig {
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
            "call_timeout": "7500ms",
            "activate_timeout": "5s",
            "deactivate_timeout": null,
            "idle_timeout": "5m",
            "placement": {
                "lease_renew_interval": "500ms",
                "lease_duration": "3s",
                "claim_grace": "1s",
                "release_timeout": "1s",
                "max_redirects": defaults.placement_max_redirects,
                "claim_concurrency": defaults.placement_claim_concurrency
            },
            "call_retry": {
                "max_attempts": defaults.call_retry.max_attempts,
                "initial_backoff": "50ms",
                "max_backoff": "400ms"
            }
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        let deactivate_timeout = self
            .deactivate_timeout
            .unwrap_or_else(|| Duration::from_millis(1).min(self.call_timeout));
        self.build_settings(deactivate_timeout)
            .validate()
            .map_err(|error| config_error(Self::NAMESPACE, describe(error)))
    }
}

#[cfg(test)]
mod tests {
    use crate::server::RuntimeConfig;
    use kxed_core::ConfigLoader;

    fn rejection(overrides: &[(&str, &str)]) -> String {
        let mut loader = ConfigLoader::testing();
        for (key, value) in overrides {
            loader = loader.with_override(key, value).unwrap();
        }
        match RuntimeConfig::from_repository(loader.load().unwrap()) {
            Ok(_) => panic!("{overrides:?} 必须在读取配置时 fail-closed"),
            Err(error) => error.to_string(),
        }
    }

    #[test]
    fn range_and_relationship_errors_name_public_keys() {
        let ttl = rejection(&[("residents.placement.lease_duration", "1s")]);
        assert!(
            ttl.contains("residents.placement.lease_duration must be at least 4 times residents.placement.lease_renew_interval"),
            "{ttl}"
        );
        assert!(!ttl.contains("placement_lease_duration"), "{ttl}");

        let instances = rejection(&[("residents.capacity.instances", "0")]);
        assert!(
            instances.contains("residents.capacity.instances must be between 1 and 262144"),
            "{instances}"
        );

        let backoff = rejection(&[("residents.call_retry.max_backoff", "10ms")]);
        assert!(
            backoff.contains("residents.call_retry.max_backoff must be at least residents.call_retry.initial_backoff"),
            "{backoff}"
        );
    }

    #[test]
    fn the_handshake_skip_rule_names_every_key_it_depends_on() {
        let message = rejection(&[
            ("residents.placement.claim_grace", "2s"),
            ("residents.call_timeout", "6s"),
        ]);
        for key in [
            "residents.placement.claim_grace",
            "residents.call_timeout",
            "residents.deactivate_timeout",
            "residents.capacity.instances",
        ] {
            assert!(message.contains(key), "{key}: {message}");
        }
    }

    /// drain 先等在途 handle 跑满 `call_timeout` 再等 `deactivate`，两段加起来超过停机窗口时实体状态来不及写回。
    #[test]
    fn call_and_deactivate_timeouts_must_fit_the_shutdown_window() {
        let message = rejection(&[
            ("residents.call_timeout", "9s"),
            ("residents.deactivate_timeout", "1s"),
        ]);
        assert!(
            message.contains(
                "residents.call_timeout + residents.deactivate_timeout must not exceed 9s 600ms"
            ),
            "{message}"
        );
        assert!(message.contains("12s shutdown window"), "{message}");

        let mut loader = ConfigLoader::testing();
        for (key, value) in [
            ("residents.call_timeout", "9s"),
            ("residents.deactivate_timeout", "600ms"),
        ] {
            loader = loader.with_override(key, value).unwrap();
        }
        assert!(RuntimeConfig::from_repository(loader.load().unwrap()).is_ok());

        // 只调长 call_timeout 时 deactivate_timeout 的缺省值随之收窄，不必两个一起改。
        let loader = ConfigLoader::testing()
            .with_override("residents.call_timeout", "9s")
            .unwrap();
        let parts = RuntimeConfig::from_repository(loader.load().unwrap())
            .unwrap()
            .into_parts();
        assert_eq!(
            parts.resident.deactivate_timeout,
            std::time::Duration::from_millis(600)
        );
    }
}
