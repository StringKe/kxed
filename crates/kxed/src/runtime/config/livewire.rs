//! `livewire.*` 配置组的 typed section：默认值、范围与 fail-closed 校验的唯一 owner。

use super::config_error;
use crate::{ConfigError, ConfigSection};
use std::time::Duration;

pub(crate) const LIVEWIRE_SECTION_NAMESPACE: &str = "livewire";

const MIN_FORWARD_TIMEOUT: Duration = Duration::from_millis(100);
const MAX_FORWARD_TIMEOUT: Duration = Duration::from_secs(30);
const BROWSER_COMMAND_TIMEOUT: Duration = Duration::from_secs(8);
const MIN_GONE_GRACE: Duration = Duration::from_millis(500);
const MAX_GONE_GRACE: Duration = Duration::from_secs(60);
const MIN_STREAM_WINDOW: usize = 1;
const MAX_STREAM_WINDOW: usize = 32;
const MIN_STREAM_BUDGET_BYTES: usize = 1024 * 1024;
const MAX_STREAM_BUDGET_BYTES: usize = 512 * 1024 * 1024;
const MIN_MAX_INFLIGHT: usize = 1;
const MAX_MAX_INFLIGHT: usize = 1024;
const MIN_SOURCE_RPS: usize = 1;
const MAX_SOURCE_RPS: usize = 4096;
const MIN_CHANNEL_CAPACITY: usize = 1;
const MAX_CHANNEL_CAPACITY: usize = 65_536;
const MIN_CONNECTION_TTL: Duration = Duration::from_secs(5);
const MAX_CONNECTION_TTL: Duration = Duration::from_secs(300);
const MIN_PENDING_UPLOADS: usize = 1;
const MAX_PENDING_UPLOADS: usize = 4096;
const MIN_STORE_BYTES: usize = 4 * 1024;
const MAX_STORE_BYTES: usize = 4 * 1024 * 1024;

const DEFAULT_STORE_BYTES: usize = 256 * 1024;
const DEFAULT_STREAM_BUDGET_BYTES: usize = 64 * 1024 * 1024;

/// 转发准入的来源判定：`disabled` 不采信任何 forwarded header，与
/// `security.trusted_proxy.policy` 的默认取值一致。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum TrustedProxyMode {
    #[default]
    Disabled,
    ForwardedHeaders,
}

impl TrustedProxyMode {
    pub(crate) fn trusts_forwarded(self) -> bool {
        matches!(self, TrustedProxyMode::ForwardedHeaders)
    }
}

/// `auto` 跟随 `fabric.seeds` 是否非空；显式 bool 强制开或关。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum SwitchMode {
    #[default]
    Auto,
    On,
    Off,
}

impl SwitchMode {
    pub(crate) fn resolve(self, clustered: bool) -> bool {
        match self {
            SwitchMode::Auto => clustered,
            SwitchMode::On => true,
            SwitchMode::Off => false,
        }
    }
}

impl<'de> serde::Deserialize<'de> for SwitchMode {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct SwitchVisitor;
        impl serde::de::Visitor<'_> for SwitchVisitor {
            type Value = SwitchMode;
            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a boolean or the string \"auto\"")
            }
            fn visit_bool<E>(self, value: bool) -> Result<SwitchMode, E> {
                Ok(if value {
                    SwitchMode::On
                } else {
                    SwitchMode::Off
                })
            }
            fn visit_str<E>(self, value: &str) -> Result<SwitchMode, E>
            where
                E: serde::de::Error,
            {
                if value == "auto" {
                    Ok(SwitchMode::Auto)
                } else {
                    Err(E::custom("must be `auto`, `true` or `false`"))
                }
            }
        }
        deserializer.deserialize_any(SwitchVisitor)
    }
}

/// `recovery` 兼容两种写法：标量只给 mode（其余键取默认），对象给全部键。
#[derive(serde::Deserialize)]
#[serde(untagged)]
enum RecoveryDe {
    Scalar(SwitchMode),
    Detailed {
        #[serde(default)]
        mode: SwitchMode,
        #[serde(default = "default_store_bytes")]
        max_store_bytes: usize,
    },
}

fn default_store_bytes() -> usize {
    DEFAULT_STORE_BYTES
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(from = "RecoveryDe")]
pub(crate) struct RecoverySettings {
    pub(crate) mode: SwitchMode,
    pub(crate) max_store_bytes: usize,
}

impl Default for RecoverySettings {
    fn default() -> Self {
        Self {
            mode: SwitchMode::Auto,
            max_store_bytes: DEFAULT_STORE_BYTES,
        }
    }
}

impl From<RecoveryDe> for RecoverySettings {
    fn from(value: RecoveryDe) -> Self {
        match value {
            RecoveryDe::Scalar(mode) => Self {
                mode,
                max_store_bytes: DEFAULT_STORE_BYTES,
            },
            RecoveryDe::Detailed {
                mode,
                max_store_bytes,
            } => Self {
                mode,
                max_store_bytes,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
pub(crate) struct ForwardSettings {
    #[serde(default)]
    pub(crate) enabled: SwitchMode,
    #[serde(with = "humantime_serde")]
    pub(crate) timeout: Duration,
    #[serde(with = "humantime_serde")]
    pub(crate) gone_grace: Duration,
    pub(crate) stream_window: usize,
    pub(crate) stream_budget_bytes: usize,
    pub(crate) max_inflight: usize,
    pub(crate) source_rps: usize,
    pub(crate) max_channels: usize,
    pub(crate) max_attachments: usize,
    #[serde(with = "humantime_serde")]
    pub(crate) connection_ttl: Duration,
    pub(crate) max_pending_uploads: usize,
    #[serde(default)]
    pub(crate) trusted_proxy: TrustedProxyMode,
}

impl Default for ForwardSettings {
    fn default() -> Self {
        Self {
            enabled: SwitchMode::Auto,
            timeout: Duration::from_secs(5),
            gone_grace: Duration::from_secs(3),
            stream_window: 8,
            stream_budget_bytes: DEFAULT_STREAM_BUDGET_BYTES,
            max_inflight: 256,
            source_rps: 32,
            max_channels: 4096,
            max_attachments: 4096,
            connection_ttl: Duration::from_secs(30),
            max_pending_uploads: 256,
            trusted_proxy: TrustedProxyMode::Disabled,
        }
    }
}

#[derive(Debug, Default, serde::Deserialize)]
pub(crate) struct LivewireSection {
    #[serde(default)]
    recovery: RecoverySettings,
    #[serde(default)]
    forward: ForwardSettings,
}

impl LivewireSection {
    pub(crate) fn recovery(&self) -> RecoverySettings {
        self.recovery
    }

    pub(crate) fn forward(&self) -> ForwardSettings {
        self.forward
    }

    fn validate_range_duration(
        &self,
        field: &str,
        value: Duration,
        min: Duration,
        max: Duration,
    ) -> Result<(), ConfigError> {
        if value < min || value > max {
            return Err(config_error(
                LIVEWIRE_SECTION_NAMESPACE,
                format!("{field} must be between {min:?} and {max:?}"),
            ));
        }
        Ok(())
    }

    fn validate_range_usize(
        &self,
        field: &str,
        value: usize,
        min: usize,
        max: usize,
    ) -> Result<(), ConfigError> {
        if value < min || value > max {
            return Err(config_error(
                LIVEWIRE_SECTION_NAMESPACE,
                format!("{field} must be in {min}..={max}"),
            ));
        }
        Ok(())
    }
}

impl ConfigSection for LivewireSection {
    const NAMESPACE: &'static str = LIVEWIRE_SECTION_NAMESPACE;

    fn defaults() -> serde_json::Value {
        serde_json::json!({
            "recovery": {
                "mode": "auto",
                "max_store_bytes": DEFAULT_STORE_BYTES
            },
            "forward": {
                "enabled": "auto",
                "timeout": "5s",
                "gone_grace": "3s",
                "stream_window": 8,
                "stream_budget_bytes": DEFAULT_STREAM_BUDGET_BYTES,
                "max_inflight": 256,
                "source_rps": 32,
                "max_channels": 4096,
                "max_attachments": 4096,
                "connection_ttl": "30s",
                "max_pending_uploads": 256,
                "trusted_proxy": "disabled"
            }
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        self.validate_range_usize(
            "recovery.max_store_bytes",
            self.recovery.max_store_bytes,
            MIN_STORE_BYTES,
            MAX_STORE_BYTES,
        )?;
        self.validate_range_duration(
            "forward.timeout",
            self.forward.timeout,
            MIN_FORWARD_TIMEOUT,
            MAX_FORWARD_TIMEOUT,
        )?;
        if self.forward.timeout >= BROWSER_COMMAND_TIMEOUT {
            return Err(config_error(
                LIVEWIRE_SECTION_NAMESPACE,
                format!("forward.timeout must stay below the browser command timeout {BROWSER_COMMAND_TIMEOUT:?}"),
            ));
        }
        self.validate_range_duration(
            "forward.gone_grace",
            self.forward.gone_grace,
            MIN_GONE_GRACE,
            MAX_GONE_GRACE,
        )?;
        self.validate_range_usize(
            "forward.stream_window",
            self.forward.stream_window,
            MIN_STREAM_WINDOW,
            MAX_STREAM_WINDOW,
        )?;
        self.validate_range_usize(
            "forward.stream_budget_bytes",
            self.forward.stream_budget_bytes,
            MIN_STREAM_BUDGET_BYTES,
            MAX_STREAM_BUDGET_BYTES,
        )?;
        self.validate_range_usize(
            "forward.max_inflight",
            self.forward.max_inflight,
            MIN_MAX_INFLIGHT,
            MAX_MAX_INFLIGHT,
        )?;
        self.validate_range_usize(
            "forward.source_rps",
            self.forward.source_rps,
            MIN_SOURCE_RPS,
            MAX_SOURCE_RPS,
        )?;
        self.validate_range_usize(
            "forward.max_channels",
            self.forward.max_channels,
            MIN_CHANNEL_CAPACITY,
            MAX_CHANNEL_CAPACITY,
        )?;
        self.validate_range_usize(
            "forward.max_attachments",
            self.forward.max_attachments,
            MIN_CHANNEL_CAPACITY,
            MAX_CHANNEL_CAPACITY,
        )?;
        self.validate_range_duration(
            "forward.connection_ttl",
            self.forward.connection_ttl,
            MIN_CONNECTION_TTL,
            MAX_CONNECTION_TTL,
        )?;
        self.validate_range_usize(
            "forward.max_pending_uploads",
            self.forward.max_pending_uploads,
            MIN_PENDING_UPLOADS,
            MAX_PENDING_UPLOADS,
        )
    }
}
