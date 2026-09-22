//! `livecell.recovery` 的取值域：`auto` 开关与标量/对象两种写法的归一。

use super::DEFAULT_STORE_BYTES;

/// `auto` 跟随 `fabric.seeds` 是否非空；显式 bool 强制开或关。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SwitchMode {
    #[default]
    Auto,
    On,
    Off,
}

impl SwitchMode {
    pub fn resolve(self, clustered: bool) -> bool {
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
pub struct RecoverySettings {
    pub mode: SwitchMode,
    pub max_store_bytes: usize,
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
