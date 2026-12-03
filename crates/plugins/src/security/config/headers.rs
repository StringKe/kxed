use super::{section_error, validate_header};
use kxed_core::ConfigError;
use serde::Deserialize;

/// 内置 Content-Security-Policy 预设模板，未显式配置 `security.headers.content_security_policy` 时生效。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CspPreset {
    /// 严格 API 默认策略：禁止默认加载源、iframe 嵌入与 base-uri。
    #[default]
    Strict,
    /// 服务端渲染 HTML 页面策略：放行同源脚本、内联样式、data: 图片与同源表单提交。
    Ssr,
    /// 小程序 / 嵌入式 WebView（如 Telegram Mini App）策略：在 SSR 基础上允许 https/wss 外部资源与宿主嵌入。
    Miniapp,
}

impl CspPreset {
    pub const fn as_header_value(self) -> &'static str {
        match self {
            Self::Strict => "default-src 'none'; frame-ancestors 'none'; base-uri 'none'",
            Self::Ssr => {
                "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self' data:; connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'"
            }
            Self::Miniapp => {
                "default-src 'self' https:; script-src 'self' 'unsafe-inline' https:; style-src 'self' 'unsafe-inline' https:; img-src 'self' data: blob: https:; font-src 'self' data: https:; connect-src 'self' https: wss:; form-action 'self'; base-uri 'self'"
            }
        }
    }
}

#[derive(Clone, Deserialize)]
#[non_exhaustive]
pub struct SecurityHeadersConfig {
    pub hsts: String,
    /// 是否允许在明文 HTTP 响应上也下发 `Strict-Transport-Security`（默认 `false`，遵守 RFC 6797 仅在 HTTPS 响应下发）。
    #[serde(default)]
    pub hsts_on_http: bool,
    /// 内置 CSP 预设模板（`strict` / `ssr` / `miniapp`）；当未显式配置 `content_security_policy` 时生效。
    #[serde(default)]
    pub csp_preset: Option<CspPreset>,
    /// 显式指定的全站默认 CSP 响应头；设置后优先于 `csp_preset` 与插件代码预设。
    #[serde(default)]
    pub content_security_policy: Option<String>,
    pub x_content_type_options: String,
    pub referrer_policy: String,
}

impl SecurityHeadersConfig {
    /// 按优先级计算生效的全站默认 CSP：显式配置 > 配置预设 > 插件预设 > `CspPreset::Strict`。
    pub fn effective_csp(&self, plugin_preset: Option<CspPreset>) -> &str {
        if let Some(explicit) = self.content_security_policy.as_deref() {
            return explicit;
        }
        self.csp_preset
            .or(plugin_preset)
            .unwrap_or(CspPreset::Strict)
            .as_header_value()
    }

    pub(super) fn validate(&self) -> Result<(), ConfigError> {
        validate_header("headers.hsts", &self.hsts)?;
        validate_hsts(&self.hsts)?;
        if let Some(csp) = &self.content_security_policy {
            validate_header("headers.content_security_policy", csp)?;
            if csp.trim().is_empty() {
                return Err(section_error(
                    "headers.content_security_policy must not be empty",
                ));
            }
        }
        if !self.x_content_type_options.eq_ignore_ascii_case("nosniff") {
            return Err(section_error(
                "headers.x_content_type_options must be nosniff",
            ));
        }
        validate_header(
            "headers.x_content_type_options",
            &self.x_content_type_options,
        )?;
        validate_referrer_policy(&self.referrer_policy)
    }
}

fn validate_hsts(value: &str) -> Result<(), ConfigError> {
    let max_age = value.split(';').find_map(|directive| {
        let directive = directive.trim().to_ascii_lowercase();
        directive
            .strip_prefix("max-age=")
            .and_then(|seconds| seconds.parse::<u64>().ok())
    });
    if max_age.is_some_and(|seconds| seconds > 0) {
        Ok(())
    } else {
        Err(section_error(
            "headers.hsts must contain a positive max-age directive",
        ))
    }
}

fn validate_referrer_policy(value: &str) -> Result<(), ConfigError> {
    const ALLOWED: [&str; 8] = [
        "no-referrer",
        "no-referrer-when-downgrade",
        "origin",
        "origin-when-cross-origin",
        "same-origin",
        "strict-origin",
        "strict-origin-when-cross-origin",
        "unsafe-url",
    ];
    if ALLOWED.contains(&value) {
        validate_header("headers.referrer_policy", value)
    } else {
        Err(section_error("headers.referrer_policy is unsupported"))
    }
}
