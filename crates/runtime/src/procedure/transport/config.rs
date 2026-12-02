//! `rpc.*`：对外入口的最低客户端世代，以及桌面与嵌入场景的放置：`remote` 是远程 kxed 的地址，`local` 是在本机执行的名字前缀。

use kxed_core::{AppErr, ConfigError, ConfigSection, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct RpcConfig {
    /// 调用声明的客户端 API 版本低于它时返回升级错误；没有声明版本的调用仍可用。
    pub min_api_version: u32,
    /// 远程 kxed 服务的 `http://` 或 `https://` 地址；配置后将未命中 `local` 前缀的对外 procedure 转发至该地址（需启用 `client` feature）。
    #[serde(default)]
    pub remote: Option<String>,
    /// 有 `remote` 时仍在本机执行的名字前缀，例如 `"fs."`。
    #[serde(default)]
    pub local: Vec<String>,
}

kxed_core::config_section!(RpcConfig, owners = [crate::procedure::ProcedurePlugin]);

impl ConfigSection for RpcConfig {
    const NAMESPACE: &'static str = "rpc";

    fn defaults() -> Value {
        json!({ "min_api_version": 1, "local": [] })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        let fail = |reason: &str| Err(ConfigError::section(Self::NAMESPACE, reason));
        if self.min_api_version == 0 {
            return fail("rpc.min_api_version must be at least 1");
        }
        match &self.remote {
            Some(remote) if !(remote.starts_with("http://") || remote.starts_with("https://")) => {
                fail("rpc.remote must be an http:// or https:// address")
            }
            None if !self.local.is_empty() => {
                fail("rpc.local only applies together with rpc.remote")
            }
            _ if self.local.iter().any(String::is_empty) => {
                fail("rpc.local prefixes must not be empty")
            }
            _ => Ok(()),
        }
    }
}

impl RpcConfig {
    pub(crate) fn check_api_version(&self, sent: Option<u32>) -> Result<(), AppErr> {
        let Some(sent) = sent else {
            return Ok(());
        };
        let minimum = self.min_api_version;
        if sent >= minimum {
            return Ok(());
        }
        Err(AppErr::new(
            StatusCode::UPGRADE_REQUIRED,
            format!(
                "this client was generated for API version {sent}, but the server requires at least {minimum}; regenerate it with `./app rpc ts`"
            ),
        )
        .with_code("rpc_upgrade_required")
        .with_detail("min_api_version", minimum.to_string()))
    }

    /// 放置表的唯一判定：没有 `remote`、名字匹配 `local` 前缀或 procedure 是 `internal` 时在本机执行。
    pub fn is_local(&self, name: &str) -> bool {
        self.remote.is_none()
            || crate::procedure::find(name)
                .is_some_and(|registration| registration.descriptor.internal)
            || self
                .local
                .iter()
                .any(|prefix| name.starts_with(prefix.as_str()))
    }
}

impl Default for RpcConfig {
    fn default() -> Self {
        Self {
            min_api_version: 1,
            remote: None,
            local: Vec::new(),
        }
    }
}
