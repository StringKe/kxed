//! Livecell 页面必须能加载 runtime.js、应用内联 style 并向同源发 POST/QUERY/WebSocket，上传端点的 body 上限必须容得下 max_upload_bytes。
//! 任何一条被收紧都会让页面在浏览器里无法工作，页面 CSP 过宽则失去对 XSS 的防护；两类问题都在启动期 fail-closed。

mod csp;

pub(super) use csp::validate_policy;

use kxed_core::http::HeaderValue;
use kxed_core::http::header::CONTENT_SECURITY_POLICY;
use kxed_core::http::middleware::{BoxHttpService, Middleware};
use kxed_core::plugin::{AppState, PluginResult, ProcessLocalProbe};
use kxed_livecell::LivecellLimits;

/// 响应未设置 `Content-Security-Policy` 时补充默认策略的原生中间件。
#[derive(Clone, Debug)]
pub(crate) struct CspLayer(HeaderValue);

impl CspLayer {
    pub(crate) fn new(value: HeaderValue) -> Self {
        Self(value)
    }
}

impl Middleware for CspLayer {
    fn wrap(&self, next: BoxHttpService) -> BoxHttpService {
        let value = self.0.clone();
        BoxHttpService::from_fn(move |req| {
            let value = value.clone();
            let next = next.clone();
            async move {
                let mut res = next.call(req).await;
                if !res.headers().contains_key(CONTENT_SECURITY_POLICY) {
                    res.headers_mut().insert(CONTENT_SECURITY_POLICY, value);
                }
                res
            }
        })
    }
}

/// 上传端点同时受核心 body 上限与 SecurityPlugin 的 body 上限约束，两者都由配置决定，预检与 build 走同一判定；transport 已固定的上限只能拒绝启动，不能替运维放大。
pub(super) fn validate_body_limits(
    probe: &ProcessLocalProbe,
    limits: &LivecellLimits,
) -> PluginResult {
    let core = probe.http_body_limit();
    if core.is_some_and(|limit| limit.max_body_bytes() < limits.max_upload_bytes) {
        return Err(CORE_BODY_LIMIT_ERROR.into());
    }
    validate_security_body_limit(probe, limits)
}

/// Livecell 与 Fly 账户路由自带的 CSP 头。只在响应还没有 CSP 时写入，handler 自己设的值优先；
/// SecurityPlugin 的全站 CSP 同样只补缺，因此这条策略不会被 `default-src 'none'` 覆盖。
pub(crate) fn csp_layer(section: &crate::livecell::LivecellConfig) -> PluginResult<CspLayer> {
    let value = HeaderValue::from_str(section.content_security_policy())
        .map_err(kxed_core::plugin::PluginError::config)?;
    Ok(CspLayer::new(value))
}

/// Livecell 的 HTTP 命令、上传与首屏挂载都在 `command_timeout` 内收尾，超时摘页再加判定余量；handler 时限更短时浏览器先拿到 504，服务端命令却可能已经提交。
/// 预检与 build 走同一判定，`server.http.handler_timeout` 由宿主经框架状态注入。
pub(super) fn validate_command_timeout(
    probe: &ProcessLocalProbe,
    limits: &LivecellLimits,
) -> PluginResult {
    let Some(handler) = probe.http_handler_timeout() else {
        return Ok(());
    };
    let handler = handler.handler_timeout();
    let bound = limits.command_response_bound();
    if handler < bound {
        return Err(format!(
            "server.http.handler_timeout {handler:?} is below the Livecell command response bound {bound:?} (command_timeout {:?} plus {:?}): raise server.http.handler_timeout to at least {bound:?} or lower LivecellLimits::command_timeout",
            limits.command_timeout,
            bound - limits.command_timeout
        )
        .into());
    }
    Ok(())
}

const CORE_BODY_LIMIT_ERROR: &str = "server.http.max_body_bytes is below the Livecell max_upload_bytes: raise server.http.max_body_bytes to at least LivecellLimits::max_upload_bytes or lower the Livecell upload limit";

/// 全站 CSP 不覆盖路由自带的值，Livecell 路由下发 `livecell.content_security_policy`，因此只需将 SecurityPlugin 的 body 上限与上传限额交叉校验。
/// SecurityPlugin 原样发布 `security` section，已注册时按 section 判定与 start 期读到的策略一致。
#[cfg(any(
    feature = "livecell-security",
    all(feature = "livecell", feature = "security")
))]
fn validate_security_body_limit(
    probe: &ProcessLocalProbe,
    limits: &LivecellLimits,
) -> PluginResult {
    if !probe.is_registered::<crate::security::SecurityPlugin>() {
        return Ok(());
    }
    let config = probe.config::<crate::security::SecurityConfig>()?;
    if config.max_body_bytes < limits.max_upload_bytes {
        return Err(body_limit_error(config.max_body_bytes, limits.max_upload_bytes).into());
    }
    Ok(())
}

/// 只认 SecurityPlugin 在 start 时发布到 AppState 的策略：配置里存在 `security` 段不等于装载了 Security，调用方必须 `after::<SecurityPlugin>()`。
#[cfg(any(
    feature = "livecell-security",
    all(feature = "livecell", feature = "security")
))]
pub(crate) fn security_policy(
    state: &AppState,
) -> Option<std::sync::Arc<crate::security::SecurityConfig>> {
    state.get::<crate::security::SecurityConfig>()
}

/// 未注册 SecurityPlugin 或 `trusted_proxy.policy` 为 `unset`：Livecell 准入与 Fly 登录来源都读 Security 写入的 `ClientIp`，此时只剩连接对端，同机反向代理后全部访客共用一个来源。
#[cfg(any(
    feature = "livecell-security",
    all(feature = "livecell", feature = "security")
))]
pub(crate) fn proxy_undeclared(state: &AppState) -> bool {
    security_policy(state).is_none_or(|config| {
        config.trusted_proxy.policy == crate::security::TrustedProxyPolicy::Unset
    })
}

#[cfg(not(any(
    feature = "livecell-security",
    all(feature = "livecell", feature = "security")
)))]
pub(crate) fn proxy_undeclared(_state: &AppState) -> bool {
    true
}

/// SecurityPlugin 未编译进本 binary 时没有可校验的加固策略。
#[cfg(not(any(
    feature = "livecell-security",
    all(feature = "livecell", feature = "security")
)))]
fn validate_security_body_limit(
    _probe: &ProcessLocalProbe,
    _limits: &LivecellLimits,
) -> PluginResult {
    Ok(())
}

#[cfg(any(
    feature = "livecell-security",
    all(feature = "livecell", feature = "security")
))]
fn body_limit_error(configured: usize, required: usize) -> String {
    format!(
        "security max_body_bytes {configured} is below the Livecell max_upload_bytes {required}: raise security.max_body_bytes to at least {required} or lower the Livecell upload limit"
    )
}

#[cfg(all(
    test,
    any(
        feature = "livecell-security",
        all(feature = "livecell", feature = "security")
    )
))]
mod tests {
    #[test]
    fn the_body_limit_error_names_the_actionable_knob() {
        let body = super::body_limit_error(1_048_576, 33_554_432);
        assert!(body.contains("security.max_body_bytes"));
        assert!(body.contains("33554432"));
    }
}
