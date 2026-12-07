use axum::http::Uri;
use kxed_core::{ConfigError, ConfigSection};
use serde::Deserialize;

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
    let Some(rest) = value
        .strip_prefix("http://")
        .or_else(|| value.strip_prefix("https://"))
        .or_else(|| value.strip_prefix("{scheme}://"))
    else {
        return false;
    };
    let split_at = rest.find(['/', '?']).unwrap_or(rest.len());
    let (authority, suffix) = rest.split_at(split_at);
    if authority.is_empty() || authority.contains('@') {
        return false;
    }
    let normalized_authority = if authority.contains('{') || authority.contains('}') {
        if authority == "{host}" {
            "host.invalid".to_owned()
        } else if let Some(port_part) = authority.strip_prefix("{host}:") {
            if port_part.parse::<u16>().is_err() {
                return false;
            }
            format!("host.invalid:{port_part}")
        } else {
            return false;
        }
    } else {
        authority.to_owned()
    };
    let probe = format!("http://{normalized_authority}{suffix}");
    if probe.contains('{') || probe.contains('}') {
        return false;
    }
    let Ok(uri) = Uri::try_from(probe.as_str()) else {
        return false;
    };
    uri.authority()
        .is_some_and(|auth| !auth.as_str().contains('@') && !auth.host().is_empty())
}
