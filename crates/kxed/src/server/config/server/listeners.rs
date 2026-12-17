use super::config_addr;
use kxed_core::ConfigError;
use std::collections::BTreeMap;
use std::net::SocketAddr;

#[derive(serde::Deserialize)]
pub(super) struct NamedBindSection {
    pub(super) bind: String,
}

/// 一种协议的具名监听地址：`server.<protocol>.listeners.<name>.bind` 逐个覆盖，其余监听用 `server.<protocol>.bind`。
#[derive(Clone, Debug)]
pub(crate) struct ListenerBinds {
    pub(crate) default: SocketAddr,
    pub(crate) named: BTreeMap<String, SocketAddr>,
}

impl ListenerBinds {
    pub(super) fn parse(
        protocol: &str,
        default: &str,
        named: &BTreeMap<String, NamedBindSection>,
    ) -> Result<Self, ConfigError> {
        let default = config_addr(&format!("server.{protocol}.bind"), default)?;
        let named = named
            .iter()
            .map(|(name, section)| {
                let path = format!("server.{protocol}.listeners.{name}.bind");
                validate_name(&path, name)?;
                Ok((name.clone(), config_addr(&path, &section.bind)?))
            })
            .collect::<Result<_, ConfigError>>()?;
        Ok(Self { default, named })
    }

    /// `explicit` 来自 `TcpService::with_bind_addr` / `UdpService::with_bind_addr`，优先于配置。
    pub(crate) fn resolve(&self, name: &str, explicit: Option<SocketAddr>) -> SocketAddr {
        explicit
            .or_else(|| self.named.get(name).copied())
            .unwrap_or(self.default)
    }
}

/// 监听名进入配置键与环境变量（`KXED__SERVER__TCP__LISTENERS__<NAME>__BIND`），只允许小写字母、数字与下划线。
pub(crate) fn validate_name(path: &str, name: &str) -> Result<(), ConfigError> {
    let valid = !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_');
    if valid {
        Ok(())
    } else {
        Err(ConfigError::Value {
            path: path.into(),
            message: "listener names use 1..=64 of [a-z0-9_]".into(),
        })
    }
}
