use kxed::config::SecretString;
use kxed::prelude::*;

/// 应用自己的 `smoke` 段：`config show` 把 `token` 显示为 `<redacted>`，环境 overlay 可以改写 `greeting`。
#[derive(Deserialize, ConfigSection)]
#[serde(deny_unknown_fields)]
pub(crate) struct SmokeConfig {
    #[config(default = "hello")]
    pub(crate) greeting: String,
    #[serde(default)]
    pub(crate) token: SecretString,
}
