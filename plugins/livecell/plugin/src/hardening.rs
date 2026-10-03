//! Livecell 页面必须能加载 runtime.js、执行内联 style 与 JSON 数据块并向同源发
//! POST/QUERY/WebSocket，上传端点的 body 上限必须容得下 max_upload_bytes。任何一条
//! 被同进程的加固策略收紧，页面在浏览器里直接不工作，所以这里启动期 fail-closed。

use kxed_core::plugin::{AppState, PluginResult};
use kxed_core::{ConfigRepository, HttpBodyLimit};
use kxed_livecell::LivecellLimits;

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

const CORE_BODY_LIMIT_ERROR: &str = "server.http.max_body_bytes is below the Livecell max_upload_bytes: raise server.http.max_body_bytes to at least LivecellLimits::max_upload_bytes or lower the Livecell upload limit";

#[cfg(feature = "security")]
pub(super) fn validate_http_hardening(
    state: &AppState,
    repository: &ConfigRepository,
    endpoint: &str,
    limits: &LivecellLimits,
) -> PluginResult {
    let Some(config) = security_policy(state, repository)? else {
        return Ok(());
    };
    check(
        endpoint,
        limits,
        config.body_limit_bytes,
        &config.headers.content_security_policy,
    )
}

/// 生效策略的两个来源：SecurityPlugin 发布到 AppState 的解析结果优先，
/// 其次是运维显式写下的 `security` 段。两者都没有即本进程没有装载加固策略。
#[cfg(feature = "security")]
fn security_policy(
    state: &AppState,
    repository: &ConfigRepository,
) -> PluginResult<Option<std::sync::Arc<kxed_plugin_security::SecurityConfig>>> {
    if let Some(config) = state.get::<kxed_plugin_security::SecurityConfig>() {
        return Ok(Some(config));
    }
    if !repository.contains("security").unwrap_or(false) {
        return Ok(None);
    }
    repository
        .section::<kxed_plugin_security::SecurityConfig>()
        .map(Some)
        .map_err(|error| kxed_core::plugin::PluginError::message(error.to_string()))
}

/// SecurityPlugin 未编译进本 binary 时没有可校验的加固策略。
#[cfg(not(feature = "security"))]
pub(super) fn validate_http_hardening(
    _state: &AppState,
    _repository: &ConfigRepository,
    _endpoint: &str,
    _limits: &LivecellLimits,
) -> PluginResult {
    Ok(())
}

#[cfg(feature = "security")]
fn check(
    endpoint: &str,
    limits: &LivecellLimits,
    body_limit_bytes: usize,
    content_security_policy: &str,
) -> PluginResult {
    if body_limit_bytes < limits.max_upload_bytes {
        return Err(body_limit_error(body_limit_bytes, limits.max_upload_bytes).into());
    }
    if let Some(missing) = missing_csp_directives(content_security_policy) {
        return Err(csp_error(endpoint, &missing).into());
    }
    Ok(())
}

#[cfg(feature = "security")]
fn body_limit_error(configured: usize, required: usize) -> String {
    format!(
        "security body_limit_bytes {configured} is below the Livecell max_upload_bytes {required}: raise security.body_limit_bytes to at least {required} or lower the Livecell upload limit"
    )
}

#[cfg(feature = "security")]
fn csp_error(endpoint: &str, missing: &[&'static str]) -> String {
    let missing = missing.join(", ");
    format!(
        "security.headers.content_security_policy blocks Livecell ({missing}): use `{}` or serve {endpoint} from a route without this policy",
        kxed_livecell::REQUIRED_CSP
    )
}

/// CSP 只做「这条策略会不会封死 Livecell」的判定：逐 directive 取生效值
/// （缺失时回落 default-src），要求 script/style/connect 三类都不是 `'none'`，
/// 且 script-src 必须含 'unsafe-eval'——Alpine 标准构建用 AsyncFunction 求值表达式。
#[cfg(feature = "security")]
fn missing_csp_directives(policy: &str) -> Option<Vec<&'static str>> {
    if policy.trim().is_empty() {
        return None;
    }
    let directives = parse_directives(policy);
    let default = directives
        .iter()
        .find(|(name, _)| name == "default-src")
        .map(|(_, value)| value.as_str());
    let mut missing = Vec::new();
    for name in ["script-src", "style-src", "connect-src"] {
        let value = directives
            .iter()
            .find(|(directive, _)| directive == name)
            .map(|(_, value)| value.as_str())
            .or(default);
        match value {
            // directive 与 default-src 都缺失时该资源类型不受限制，页面可用。
            None => continue,
            Some(value) if blocks_everything(value) => missing.push(name),
            Some(value) if name == "script-src" && !allows_eval(value) => {
                missing.push("script-src ('unsafe-eval')")
            }
            Some(_) => continue,
        }
    }
    (!missing.is_empty()).then_some(missing)
}

#[cfg(feature = "security")]
fn allows_eval(value: &str) -> bool {
    value
        .split_whitespace()
        .any(|source| source == "'unsafe-eval'")
}

#[cfg(feature = "security")]
fn parse_directives(policy: &str) -> Vec<(String, String)> {
    policy
        .split(';')
        .filter_map(|part| {
            let part = part.trim();
            let (name, value) = part.split_once(char::is_whitespace)?;
            Some((name.to_ascii_lowercase(), value.trim().to_string()))
        })
        .collect()
}

#[cfg(feature = "security")]
fn blocks_everything(value: &str) -> bool {
    let sources: Vec<&str> = value.split_whitespace().collect();
    sources.is_empty() || sources.iter().all(|source| *source == "'none'")
}

#[cfg(all(test, feature = "security"))]
mod tests {
    use super::*;

    #[test]
    fn the_default_locked_down_policy_is_reported_for_every_blocked_directive() {
        let missing =
            missing_csp_directives("default-src 'none'; frame-ancestors 'none'; base-uri 'none'")
                .expect("locked down policy blocks Livecell");
        assert_eq!(missing, vec!["script-src", "style-src", "connect-src"]);
    }

    #[test]
    fn a_policy_that_allows_self_and_websockets_passes() {
        assert!(missing_csp_directives(
            "default-src 'self'; script-src 'self' 'unsafe-inline' 'unsafe-eval'; style-src 'self' 'unsafe-inline'; connect-src 'self' ws: wss:; base-uri 'none'"
        )
        .is_none());
        assert!(missing_csp_directives(kxed_livecell::REQUIRED_CSP).is_none());
        assert!(missing_csp_directives("frame-ancestors 'none'").is_none());
        assert!(missing_csp_directives("").is_none());
    }

    #[test]
    fn a_script_src_without_unsafe_eval_is_reported_as_blocking() {
        let missing =
            missing_csp_directives("default-src 'self'; script-src 'self' 'unsafe-inline'")
                .expect("Alpine cannot evaluate expressions without 'unsafe-eval'");
        assert_eq!(missing, vec!["script-src ('unsafe-eval')"]);
        // 只写 default-src 时它同样是 script-src 的生效值，回落判定必须一致。
        assert!(missing_csp_directives("default-src 'self' 'unsafe-eval'").is_none());
    }

    #[test]
    fn a_partially_relaxed_policy_reports_only_the_blocked_directive() {
        let missing = missing_csp_directives(
            "default-src 'none'; script-src 'self' 'unsafe-eval'; style-src 'self'; connect-src 'none'",
        )
        .expect("connect-src is still closed");
        assert_eq!(missing, vec!["connect-src"]);
    }

    #[test]
    fn the_error_messages_name_the_actionable_knob() {
        let body = body_limit_error(1_048_576, 33_554_432);
        assert!(body.contains("security.body_limit_bytes"));
        assert!(body.contains("33554432"));
        let csp = csp_error("/_livecell", &["script-src"]);
        assert!(csp.contains("'unsafe-eval'"));
        assert!(csp.contains("connect-src 'self';"));
        assert!(!csp.contains("ws:"));
        assert!(csp.contains("/_livecell"));
    }
}
