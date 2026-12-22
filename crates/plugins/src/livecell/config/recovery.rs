//! `livecell.recovery` 的取值域：`auto` 开关与标量/对象两种写法的归一。

use super::DEFAULT_STORE_BYTES;
use kxed_core::ConfigError;
use serde::de::{self, value::MapAccessDeserializer, MapAccess, Visitor};
use serde::{Deserialize, Deserializer};
use std::fmt;

/// `auto` 在启动配置声明集群、或进程以 `web` 角色/多进程拓扑运行时立即开启，否则在运行期首次观察到集群成员时开启；显式 bool 强制开或关，`resolve` 给出启动期的取值。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LivecellSwitchMode {
    #[default]
    Auto,
    On,
    Off,
}

impl LivecellSwitchMode {
    pub fn resolve(self, auto_enabled: bool) -> bool {
        match self {
            LivecellSwitchMode::Auto => auto_enabled,
            LivecellSwitchMode::On => true,
            LivecellSwitchMode::Off => false,
        }
    }

    /// `livecell.forward.enabled` 的建转发器判定，build、start 与预检共用：不接公开连接的进程不铸造 token，没有 page 会被转发进来，`auto` 因此不建；显式 `true` 却不接公开连接是配置矛盾，fail-closed。
    pub fn should_build_forward(
        self,
        accepts_public_connections: bool,
    ) -> Result<bool, ConfigError> {
        match self {
            LivecellSwitchMode::On if !accepts_public_connections => Err(super::config_error(
                "Livecell forward requires PUBLIC_CONNECTIONS: enable server.public.enabled or set livecell.forward.enabled = false",
            )),
            LivecellSwitchMode::On => Ok(true),
            LivecellSwitchMode::Auto => Ok(accepts_public_connections),
            LivecellSwitchMode::Off => Ok(false),
        }
    }

    fn from_bool(value: bool) -> Self {
        if value {
            LivecellSwitchMode::On
        } else {
            LivecellSwitchMode::Off
        }
    }

    /// 环境变量只提供文本，`true`/`false` 与 TOML 布尔同义。
    fn from_text<E: de::Error>(value: &str) -> Result<Self, E> {
        match value {
            "auto" => Ok(LivecellSwitchMode::Auto),
            "true" => Ok(LivecellSwitchMode::On),
            "false" => Ok(LivecellSwitchMode::Off),
            _ => Err(E::custom("must be `auto`, `true` or `false`")),
        }
    }
}

struct SwitchVisitor;

impl Visitor<'_> for SwitchVisitor {
    type Value = LivecellSwitchMode;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a boolean or the string \"auto\"")
    }

    fn visit_bool<E>(self, value: bool) -> Result<LivecellSwitchMode, E> {
        Ok(LivecellSwitchMode::from_bool(value))
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<LivecellSwitchMode, E> {
        LivecellSwitchMode::from_text(value)
    }
}

impl<'de> Deserialize<'de> for LivecellSwitchMode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(SwitchVisitor)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct RecoveryConfig {
    pub enabled: LivecellSwitchMode,
    pub max_store_bytes: usize,
}

impl RecoveryConfig {
    fn scalar(enabled: LivecellSwitchMode) -> Self {
        Self {
            enabled,
            max_store_bytes: DEFAULT_STORE_BYTES,
        }
    }
}

impl Default for RecoveryConfig {
    fn default() -> Self {
        Self::scalar(LivecellSwitchMode::Auto)
    }
}

#[derive(Deserialize)]
struct DetailedRecovery {
    #[serde(default)]
    enabled: LivecellSwitchMode,
    #[serde(default = "default_store_bytes")]
    max_store_bytes: usize,
}

fn default_store_bytes() -> usize {
    DEFAULT_STORE_BYTES
}

/// 标量只给 enabled（其余键取默认），对象给全部键。
/// 不用 untagged 枚举：它先把值缓冲成 `Content`，数字文本无法再按 usize 解析，拼错的键也绕过 unknown-field 检查。
struct RecoveryVisitor;

impl<'de> Visitor<'de> for RecoveryVisitor {
    type Value = RecoveryConfig;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a recovery switch or a table with `enabled` and `max_store_bytes`")
    }

    fn visit_bool<E>(self, value: bool) -> Result<RecoveryConfig, E> {
        Ok(RecoveryConfig::scalar(LivecellSwitchMode::from_bool(value)))
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<RecoveryConfig, E> {
        LivecellSwitchMode::from_text(value).map(RecoveryConfig::scalar)
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<RecoveryConfig, A::Error> {
        let detailed = DetailedRecovery::deserialize(MapAccessDeserializer::new(map))?;
        Ok(RecoveryConfig {
            enabled: detailed.enabled,
            max_store_bytes: detailed.max_store_bytes,
        })
    }
}

impl<'de> Deserialize<'de> for RecoveryConfig {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(RecoveryVisitor)
    }
}
