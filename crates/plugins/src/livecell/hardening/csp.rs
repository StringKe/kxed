//! `livecell.content_security_policy` 的两道启动期判定：会不会封死 Livecell，会不会放得过宽。
//! 两者都按 CSP3 回落链取 directive 的生效值。

use kxed_core::plugin::PluginResult;

pub(crate) fn validate_policy(endpoint: &str, policy: &str) -> PluginResult {
    if let Some(missing) = missing_csp_directives(policy) {
        return Err(blocked_error(endpoint, &missing).into());
    }
    if let Some(wide) = too_wide(policy) {
        return Err(wide_error(&wide).into());
    }
    Ok(())
}

fn blocked_error(endpoint: &str, missing: &[String]) -> String {
    format!(
        "livecell.content_security_policy blocks Livecell ({}): use `{}` or relax the policy for {endpoint}",
        missing.join(", "),
        kxed_livecell::REQUIRED_CSP
    )
}

fn wide_error(wide: &[String]) -> String {
    format!(
        "livecell.content_security_policy is too permissive ({}): start from `{}`",
        wide.join(", "),
        kxed_livecell::REQUIRED_CSP
    )
}

/// 每项是（报告名、CSP3 回落链、是否必须放行内联）；style 属性与 `<style>` 元素各有自己的 directive，动态 CSS 变量与 morph 写 style 属性走前者，组件经 `ViewAsset::InlineCss` 输出的样式走后者。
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

/// script 的两条回落链：`<script>` 元素与内联事件属性分别取值，任一条放宽都会让注入的标记执行。
const SCRIPT_CHAINS: [&[&str]; 2] = [
    &["script-src-elem", "script-src", "default-src"],
    &["script-src-attr", "script-src", "default-src"],
];

/// 这些来源让注入的 HTML 能执行脚本：任意内联、eval，或任意 host 与 scheme 上的脚本文件。
const WIDE_SCRIPT_SOURCES: [&str; 7] = [
    "'unsafe-eval'",
    "'unsafe-inline'",
    "*",
    "data:",
    "blob:",
    "http:",
    "https:",
];

/// 封死判定：script、style、connect 的生效值都不能是 `'none'`，style 还必须真正放行内联。
/// 报告名优先用实际生效的细分 directive。
fn missing_csp_directives(policy: &str) -> Option<Vec<String>> {
    let directives = parse_directives(policy);
    let mut missing = Vec::new();
    for (label, chain, needs_inline) in CSP_CHECKS {
        // 回落链上的 directive 全部缺失时该资源类型不受限制，页面可用。
        let Some((name, value)) = effective(&directives, chain) else {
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

/// 过宽判定：script 生效值含放宽来源或根本不受限，缺 `base-uri` 或 `frame-ancestors`。
fn too_wide(policy: &str) -> Option<Vec<String>> {
    let directives = parse_directives(policy);
    let mut wide = Vec::new();
    for chain in SCRIPT_CHAINS {
        let Some((name, value)) = effective(&directives, chain) else {
            push_unique(&mut wide, "script-src (missing)".to_string());
            continue;
        };
        for source in value.split_whitespace().map(str::to_ascii_lowercase) {
            if WIDE_SCRIPT_SOURCES.contains(&source.as_str()) || any_host(&source) {
                push_unique(&mut wide, format!("{name} {source}"));
            }
        }
    }
    for required in ["base-uri", "frame-ancestors"] {
        if !directives.iter().any(|(name, _)| name == required) {
            wide.push(format!("{required} (missing)"));
        }
    }
    if let Some((_, value)) = effective(&directives, &["form-action"]) {
        for source in value.split_whitespace().map(str::to_ascii_lowercase) {
            if matches!(
                source.as_str(),
                "*" | "http:" | "https:" | "data:" | "blob:"
            ) || any_host(&source)
            {
                push_unique(&mut wide, format!("form-action {source}"));
            }
        }
    }
    (!wide.is_empty()).then_some(wide)
}

/// host 为 `*` 的 host-source（`https://*`、`*:443`、`wss://*/x`）放行任意 host，与 scheme-source 等价；`*.example.com` 只放行子域。
fn any_host(source: &str) -> bool {
    let rest = source.split_once("://").map_or(source, |(_, rest)| rest);
    rest.split([':', '/']).next() == Some("*")
}

fn push_unique(entries: &mut Vec<String>, entry: String) {
    if !entries.contains(&entry) {
        entries.push(entry);
    }
}

fn effective<'a>(
    directives: &'a [(String, String)],
    chain: &[&'static str],
) -> Option<(&'static str, &'a str)> {
    chain.iter().find_map(|name| {
        directives
            .iter()
            .find(|(directive, _)| directive == name)
            .map(|(_, value)| (*name, value.as_str()))
    })
}

/// 同一 directive 里出现 nonce 或 hash 时浏览器忽略 `'unsafe-inline'`。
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

/// 同名 directive 只认第一个，与浏览器一致。
fn parse_directives(policy: &str) -> Vec<(String, String)> {
    let mut directives: Vec<(String, String)> = Vec::new();
    for part in policy.split(';') {
        let mut words = part.trim().splitn(2, char::is_whitespace);
        let Some(name) = words.next().filter(|name| !name.is_empty()) else {
            continue;
        };
        let name = name.to_ascii_lowercase();
        if directives.iter().all(|(seen, _)| *seen != name) {
            let value = words.next().unwrap_or("").trim().to_string();
            directives.push((name, value));
        }
    }
    directives
}

fn blocks_everything(value: &str) -> bool {
    let sources: Vec<&str> = value.split_whitespace().collect();
    sources.is_empty() || sources.iter().all(|source| *source == "'none'")
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed_livecell::REQUIRED_CSP;

    #[test]
    fn the_required_policy_is_neither_blocked_nor_too_wide() {
        assert!(missing_csp_directives(REQUIRED_CSP).is_none());
        assert!(too_wide(REQUIRED_CSP).is_none());
        assert!(validate_policy("/_livecell", REQUIRED_CSP).is_ok());
    }

    #[test]
    fn every_permissive_script_source_is_reported() {
        let base = "default-src 'self'; style-src 'self' 'unsafe-inline'; base-uri 'none'; frame-ancestors 'none'";
        for source in WIDE_SCRIPT_SOURCES {
            let policy = format!("{base}; script-src 'self' {source}");
            let wide = too_wide(&policy).unwrap_or_default();
            assert!(
                wide.contains(&format!("script-src {source}")),
                "{policy}: {wide:?}"
            );
        }
        // 大小写不影响判定，且 default-src 作为 script 的回落值同样受检。
        let fallback = "default-src 'self' 'UNSAFE-EVAL'; style-src 'unsafe-inline'; base-uri 'none'; frame-ancestors 'none'";
        assert_eq!(
            too_wide(fallback),
            Some(vec!["default-src 'unsafe-eval'".to_string()])
        );
        // img-src 的 data: 不让脚本执行，不算过宽。
        assert!(too_wide(REQUIRED_CSP).is_none());
    }

    #[test]
    fn a_wildcard_host_source_is_reported_and_a_subdomain_wildcard_is_not() {
        let base = "default-src 'self'; style-src 'self' 'unsafe-inline'; base-uri 'none'; frame-ancestors 'none'";
        for source in [
            "https://*",
            "HTTP://*:8080",
            "wss://*/scripts/",
            "*:443",
            "*/x",
        ] {
            let policy = format!("{base}; script-src 'self' {source}");
            assert_eq!(
                too_wide(&policy),
                Some(vec![format!("script-src {}", source.to_ascii_lowercase())]),
                "{policy}"
            );
        }
        for source in [
            "https://*.example.com",
            "https://cdn.example.com:*",
            "'self'",
        ] {
            let policy = format!("{base}; script-src 'self' {source}");
            assert_eq!(too_wide(&policy), None, "{policy}");
        }
    }

    #[test]
    fn a_relaxed_attribute_or_element_chain_is_reported() {
        let policy = "default-src 'self'; script-src-attr 'unsafe-inline'; style-src 'self' 'unsafe-inline'; base-uri 'none'; frame-ancestors 'none'";
        assert_eq!(
            too_wide(policy),
            Some(vec!["script-src-attr 'unsafe-inline'".to_string()])
        );
    }

    #[test]
    fn an_unrestricted_script_or_a_missing_frame_or_base_directive_is_too_wide() {
        assert_eq!(
            too_wide("style-src 'unsafe-inline'; base-uri 'none'; frame-ancestors 'none'"),
            Some(vec!["script-src (missing)".to_string()])
        );
        assert_eq!(
            too_wide("default-src 'self'; frame-ancestors 'none'"),
            Some(vec!["base-uri (missing)".to_string()])
        );
        assert_eq!(
            too_wide("default-src 'self'; base-uri 'none'"),
            Some(vec!["frame-ancestors (missing)".to_string()])
        );
        let error = validate_policy(
            "/_livecell",
            "default-src 'self' 'unsafe-inline'; base-uri 'none'",
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("too permissive"), "{error}");
        assert!(error.contains("frame-ancestors (missing)"), "{error}");
    }

    #[test]
    fn the_locked_down_policy_is_reported_for_every_blocked_directive() {
        let missing =
            missing_csp_directives("default-src 'none'; frame-ancestors 'none'; base-uri 'none'")
                .expect("locked down policy blocks Livecell");
        assert_eq!(missing, vec!["script-src", "style-src", "connect-src"]);
        let error = validate_policy("/_livecell", "default-src 'none'")
            .unwrap_err()
            .to_string();
        assert!(error.contains("blocks Livecell"), "{error}");
        assert!(error.contains("/_livecell"), "{error}");
    }

    #[test]
    fn a_style_src_without_unsafe_inline_is_reported_as_blocking() {
        assert_eq!(
            missing_csp_directives("default-src 'self'; style-src 'self'"),
            Some(vec!["style-src ('unsafe-inline')".to_string()])
        );
        assert_eq!(
            missing_csp_directives("default-src 'self'"),
            Some(vec!["style-src ('unsafe-inline')".to_string()])
        );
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
    fn explicit_element_and_attribute_directives_override_their_fallbacks() {
        let missing = missing_csp_directives(
            "default-src 'self'; style-src 'self' 'unsafe-inline'; style-src-attr 'none'; script-src-elem 'none'",
        )
        .expect("style-src-attr and script-src-elem override their fallbacks");
        assert_eq!(missing, vec!["script-src-elem", "style-src-attr"]);
        assert_eq!(
            missing_csp_directives(
                "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; connect-src 'none'"
            ),
            Some(vec!["connect-src".to_string()])
        );
    }

    #[test]
    fn wildcard_form_action_is_too_wide_while_scoped_sso_origins_pass() {
        let base = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; base-uri 'none'; frame-ancestors 'none'";
        for bad in ["*", "https:", "http:", "https://*", "*:8080"] {
            let policy = format!("{base}; form-action 'self' {bad}");
            assert_eq!(too_wide(&policy), Some(vec![format!("form-action {bad}")]));
        }
        let ok = format!(
            "{base}; form-action 'self' https://hub.example.com 127.0.0.1:* *.corp.example.com:*"
        );
        assert!(validate_policy("/_livecell", &ok).is_ok());
    }
}
