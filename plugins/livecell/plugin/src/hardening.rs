//! Livecell 页面必须能加载 runtime.js、应用内联 style 并向同源发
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
fn csp_error(endpoint: &str, missing: &[String]) -> String {
    let missing = missing.join(", ");
    format!(
        "security.headers.content_security_policy blocks Livecell ({missing}): use `{}` or serve {endpoint} from a route without this policy",
        kxed_livecell::REQUIRED_CSP
    )
}

/// 每项是（报告名、CSP3 回落链、是否必须放行内联）。style 属性与 `<style>` 元素各有
/// 自己的 directive：动态 CSS 变量与 morph 写 style 属性走前者，Trix 注入的样式走后者。
#[cfg(feature = "security")]
const CSP_CHECKS: [(&str, &[&str], bool); 4] = [
    (
        "script-src",
        &["script-src-elem", "script-src", "default-src"],
        false,
    ),
    (
        "style-src",
        &["style-src-elem", "style-src", "default-src"],
        true,
    ),
    (
        "style-src",
        &["style-src-attr", "style-src", "default-src"],
        true,
    ),
    ("connect-src", &["connect-src", "default-src"], false),
];

/// CSP 只做「这条策略会不会封死 Livecell」的判定：按回落链取生效值，script、style、connect
/// 都不能是 `'none'`，style 还必须真正放行内联。报告名优先用实际生效的细分 directive。
#[cfg(feature = "security")]
fn missing_csp_directives(policy: &str) -> Option<Vec<String>> {
    if policy.trim().is_empty() {
        return None;
    }
    let directives = parse_directives(policy);
    let mut missing = Vec::new();
    for (label, chain, needs_inline) in CSP_CHECKS {
        // 回落链上的 directive 全部缺失时该资源类型不受限制，页面可用。
        let Some((name, value)) = chain.iter().find_map(|name| {
            directives
                .iter()
                .find(|(directive, _)| directive == name)
                .map(|(_, value)| (*name, value.as_str()))
        }) else {
            continue;
        };
        let label = if name.ends_with("-elem") || name.ends_with("-attr") {
            name
        } else {
            label
        };
        let entry = if blocks_everything(value) {
            label.to_string()
        } else if needs_inline && !allows_inline(value) {
            format!("{label} ('unsafe-inline')")
        } else {
            continue;
        };
        if !missing.contains(&entry) {
            missing.push(entry);
        }
    }
    (!missing.is_empty()).then_some(missing)
}

/// 同一 directive 里出现 nonce 或 hash 时浏览器忽略 `'unsafe-inline'`。
#[cfg(feature = "security")]
fn allows_inline(value: &str) -> bool {
    let sources: Vec<String> = value
        .split_whitespace()
        .map(str::to_ascii_lowercase)
        .collect();
    sources.iter().any(|source| source == "'unsafe-inline'")
        && !sources.iter().any(|source| {
            ["'nonce-", "'sha256-", "'sha384-", "'sha512-"]
                .iter()
                .any(|prefix| source.starts_with(prefix))
        })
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
            "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; connect-src 'self' ws: wss:; base-uri 'none'"
        )
        .is_none());
        assert!(missing_csp_directives(kxed_livecell::REQUIRED_CSP).is_none());
        assert!(!kxed_livecell::REQUIRED_CSP.contains("'unsafe-eval'"));
        assert!(missing_csp_directives("frame-ancestors 'none'").is_none());
        assert!(missing_csp_directives("").is_none());
    }

    #[test]
    fn a_style_src_without_unsafe_inline_is_reported_as_blocking() {
        let missing = missing_csp_directives("default-src 'self'; style-src 'self'")
            .expect("style attributes and Trix styles need 'unsafe-inline'");
        assert_eq!(missing, vec!["style-src ('unsafe-inline')"]);
        // 只写 default-src 时它同样是 style-src 的生效值，回落判定必须一致。
        assert_eq!(
            missing_csp_directives("default-src 'self'"),
            Some(vec!["style-src ('unsafe-inline')".to_string()])
        );
        assert!(missing_csp_directives("default-src 'self' 'unsafe-inline'").is_none());
    }

    #[test]
    fn a_nonce_or_hash_disables_unsafe_inline_in_the_same_directive() {
        for source in ["'nonce-abc'", "'sha256-abc='", "'SHA512-abc='"] {
            let policy = format!("default-src 'self'; style-src 'self' 'unsafe-inline' {source}");
            assert_eq!(
                missing_csp_directives(&policy),
                Some(vec!["style-src ('unsafe-inline')".to_string()]),
                "{policy}"
            );
        }
    }

    #[test]
    fn explicit_element_and_attribute_directives_override_style_src() {
        let missing = missing_csp_directives(
            "default-src 'self'; style-src 'self' 'unsafe-inline'; style-src-attr 'none'; script-src-elem 'none'",
        )
        .expect("style-src-attr and script-src-elem override their fallbacks");
        assert_eq!(missing, vec!["script-src-elem", "style-src-attr"]);
        let missing =
            missing_csp_directives("default-src 'self' 'unsafe-inline'; style-src-elem 'self'")
                .expect("style-src-elem drops 'unsafe-inline' for <style> elements");
        assert_eq!(missing, vec!["style-src-elem ('unsafe-inline')"]);
    }

    #[test]
    fn a_partially_relaxed_policy_reports_only_the_blocked_directive() {
        let missing = missing_csp_directives(
            "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; connect-src 'none'",
        )
        .expect("connect-src is still closed");
        assert_eq!(missing, vec!["connect-src"]);
    }

    #[test]
    fn the_error_messages_name_the_actionable_knob() {
        let body = body_limit_error(1_048_576, 33_554_432);
        assert!(body.contains("security.body_limit_bytes"));
        assert!(body.contains("33554432"));
        let csp = csp_error("/_livecell", &["style-src ('unsafe-inline')".to_string()]);
        assert!(csp.contains("style-src ('unsafe-inline')"));
        assert!(csp.contains("connect-src 'self';"));
        assert!(!csp.contains("ws:"));
        assert!(csp.contains("/_livecell"));
    }
}
