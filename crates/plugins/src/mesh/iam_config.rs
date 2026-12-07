use kxed_core::{ConfigError, ConfigSection};
use kxed_utils::net::strip_ipv6_brackets;
use kxed_utils::url::UrlBuilder;
use serde::Deserialize;
use std::net::Ipv6Addr;

/// `[mesh.iam]` 配置子节：声明本应用对外可访问的后台入口 `admin_url`，消除代码中硬编码地址。
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct MeshIamConfig {
    /// 本应用对外暴露的 Fly 后台入口 URL（如 `https://billing.example.com/admin` 或 `http://{host}:18100/admin`），配置后在启动时覆盖 `AppManifest::admin_url`。
    #[serde(default)]
    pub admin_url: Option<String>,
}

impl MeshIamConfig {
    pub(crate) fn validate(&self) -> Result<(), ConfigError> {
        if let Some(url) = &self.admin_url {
            if !valid_admin_url(url.trim()) {
                return Err(ConfigError::section(
                    super::config::MeshConfig::NAMESPACE,
                    "iam.admin_url must be a valid http://, https://, {scheme}:// (optionally with {host}) or local / URL",
                ));
            }
        }
        Ok(())
    }
}

fn valid_admin_url(value: &str) -> bool {
    if value.is_empty()
        || value.len() > 1_024
        || value
            .bytes()
            .any(|b| b.is_ascii_control() || b == b' ' || b == b'\\' || b == b'#')
    {
        return false;
    }
    if value.starts_with('/') {
        return !value.starts_with("//") && !value.contains('{') && !value.contains('}');
    }
    let Some((_, rest)) = value.split_once("://") else {
        return false;
    };
    let split_at = rest.find(['/', '?']).unwrap_or(rest.len());
    let (raw_authority, suffix) = rest.split_at(split_at);
    if raw_authority.contains('@') || suffix.contains('{') || suffix.contains('}') {
        return false;
    }
    let Ok(parsed) = UrlBuilder::parse(value) else {
        return false;
    };
    if !matches!(parsed.scheme_str(), Some("http" | "https" | "{scheme}"))
        || parsed.has_credentials()
    {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    if (host.contains('{') || host.contains('}')) && host != "{host}" {
        return false;
    }
    if host.starts_with('[') && strip_ipv6_brackets(host).parse::<Ipv6Addr>().is_err() {
        return false;
    }
    !host.is_empty()
}
