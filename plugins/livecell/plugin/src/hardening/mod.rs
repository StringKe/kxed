//! Livecell 页面必须能加载 runtime.js、应用内联 style 并向同源发 POST/QUERY/WebSocket，
//! 上传端点的 body 上限必须容得下 max_upload_bytes。任何一条被收紧，页面在浏览器里直接不工作；
//! 页面自己的 CSP 放得过宽则失去 XSS 防线。两类问题都在启动期 fail-closed。

mod csp;

pub(super) use csp::validate_policy;

use axum::http::header::CONTENT_SECURITY_POLICY;
use axum::http::HeaderValue;
use kxed_core::plugin::{AppState, PluginResult};
use kxed_core::HttpBodyLimit;
use kxed_livecell::LivecellLimits;
use tower_http::set_header::SetResponseHeaderLayer;

/// 核心 body 上限对全部路由生效，transport 在 plugin 启动前已经固定，这里只能拒绝启动，
/// 不能替运维放大它。host 没有注入上限时本进程没有可校验的核心约束。
pub(super) fn validate_core_body_limit(state: &AppState, limits: &LivecellLimits) -> PluginResult {
    match state.get::<HttpBodyLimit>() {
        Some(limit) if limit.max_body_bytes() < limits.max_upload_bytes => {
            Err(CORE_BODY_LIMIT_ERROR.into())
        }
        _ => Ok(()),
    }
}

/// Livecell 与 Fly 账户路由自带的 CSP 头。只在响应还没有 CSP 时写入，handler 自己设的值优先；
/// SecurityPlugin 的全站 CSP 同样只补缺，因此这条策略不会被 `default-src 'none'` 覆盖。
pub(crate) fn csp_layer(
    section: &crate::LivecellSection,
) -> PluginResult<SetResponseHeaderLayer<HeaderValue>> {
    let value = HeaderValue::from_str(section.content_security_policy())
        .map_err(|error| kxed_core::plugin::PluginError::message(error.to_string()))?;
    Ok(SetResponseHeaderLayer::if_not_present(
        CONTENT_SECURITY_POLICY,
        value,
    ))
}

const CORE_BODY_LIMIT_ERROR: &str = "server.http.max_body_bytes is below the Livecell max_upload_bytes: raise server.http.max_body_bytes to at least LivecellLimits::max_upload_bytes or lower the Livecell upload limit";

/// 全站 CSP 不覆盖路由自带的值，Livecell 路由下发 `livecell.content_security_policy`，
/// 因此这里只剩 SecurityPlugin 的 body 上限需要与上传限额交叉校验。
#[cfg(feature = "security")]
pub(super) fn validate_http_hardening(state: &AppState, limits: &LivecellLimits) -> PluginResult {
    let Some(config) = security_policy(state) else {
        return Ok(());
    };
    if config.body_limit_bytes < limits.max_upload_bytes {
        return Err(body_limit_error(config.body_limit_bytes, limits.max_upload_bytes).into());
    }
    Ok(())
}

/// 只认 SecurityPlugin 在 start 时发布到 AppState 的策略：配置里残留的 `security` 段
/// 不等于装载了 Security，不能据此采信转发头。调用方必须 `after::<SecurityPlugin>()`。
#[cfg(feature = "security")]
pub(crate) fn security_policy(
    state: &AppState,
) -> Option<std::sync::Arc<kxed_plugin_security::SecurityConfig>> {
    state.get::<kxed_plugin_security::SecurityConfig>()
}

/// SecurityPlugin 未编译进本 binary 时没有可校验的加固策略。
#[cfg(not(feature = "security"))]
pub(super) fn validate_http_hardening(_state: &AppState, _limits: &LivecellLimits) -> PluginResult {
    Ok(())
}

#[cfg(feature = "security")]
fn body_limit_error(configured: usize, required: usize) -> String {
    format!(
        "security body_limit_bytes {configured} is below the Livecell max_upload_bytes {required}: raise security.body_limit_bytes to at least {required} or lower the Livecell upload limit"
    )
}

#[cfg(all(test, feature = "security"))]
mod tests {
    #[test]
    fn the_body_limit_error_names_the_actionable_knob() {
        let body = super::body_limit_error(1_048_576, 33_554_432);
        assert!(body.contains("security.body_limit_bytes"));
        assert!(body.contains("33554432"));
    }
}
