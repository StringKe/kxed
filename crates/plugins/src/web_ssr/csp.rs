use kxed_core::http::header::{CONTENT_SECURITY_POLICY, Entry};
use kxed_core::http::{HeaderMap, HeaderValue};
use kxed_core::plugin::PluginRun;

/// 当未配置 `web_ssr.csp_policy` 且未注册 `SecurityPlugin` 时，自动 CSP nonce 响应头使用的默认 SSR 策略模板。
pub(crate) const DEFAULT_SSR_CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self' data:; connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'";

/// 根据插件/配置选项与已注册的 `SecurityPlugin` 生效 CSP 解析自动 nonce 响应头的基准策略模板。
pub(crate) fn resolve_csp_nonce_template(
    ctx: &PluginRun,
    enabled: bool,
    configured_policy: Option<String>,
) -> Option<String> {
    if !enabled {
        return None;
    }
    if let Some(policy) = configured_policy {
        return Some(policy);
    }
    #[cfg(feature = "security")]
    if let Some(effective) = ctx
        .app_state()
        .get::<crate::security::EffectiveDefaultCsp>()
    {
        return Some(effective.0.clone());
    }
    let _ = ctx;
    Some(DEFAULT_SSR_CSP.to_owned())
}

const NONCE_PLACEHOLDER: &str = "{nonce}";
const MAX_CSP_POLICY_BYTES: usize = 8_192;

/// 校验用户显式配置的 CSP 策略模板是否为合法且有界的 HTTP 响应头值。
pub(crate) fn validate_csp_policy(policy: &str) -> Result<(), String> {
    let trimmed = policy.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_CSP_POLICY_BYTES {
        return Err("csp_policy must be a non-empty bounded HTTP header value".to_owned());
    }
    HeaderValue::from_str(trimmed)
        .map(|_| ())
        .map_err(|_| "csp_policy is not a valid HTTP header value".to_owned())
}

/// 将单次请求的 `csp_nonce` 注入 CSP 策略字符串。
/// 若策略包含 `{nonce}` 占位符则直接替换；否则在 `script-src`（缺失时继承 `default-src` 构造 `script-src`）追加 `'nonce-<nonce>'`。
pub(crate) fn inject_csp_nonce(csp: &str, nonce: &str) -> String {
    if !is_safe_nonce(nonce) {
        return csp.to_owned();
    }
    if csp.contains(NONCE_PLACEHOLDER) {
        return csp.replace(NONCE_PLACEHOLDER, nonce);
    }
    let nonce_token = format!("'nonce-{nonce}'");
    let mut directives = Vec::new();
    let mut default_sources: Option<Vec<&str>> = None;
    let mut has_script_src = false;

    for raw in csp.split(';') {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut tokens = trimmed.split_ascii_whitespace();
        let Some(name) = tokens.next() else {
            continue;
        };
        let sources: Vec<&str> = tokens.collect();
        if name.eq_ignore_ascii_case("default-src") {
            default_sources = Some(sources);
            directives.push(trimmed.to_owned());
        } else if name.eq_ignore_ascii_case("script-src") {
            has_script_src = true;
            directives.push(append_script_nonce(&sources, &nonce_token));
        } else {
            directives.push(trimmed.to_owned());
        }
    }

    if !has_script_src {
        let base: Vec<&str> = match default_sources {
            Some(sources) => sources,
            None => vec!["'self'"],
        };
        directives.push(append_script_nonce(&base, &nonce_token));
    }

    directives.join("; ")
}

/// 当启用自动 CSP nonce 注入时，为响应写入或补齐带当次请求 `'nonce-...'` 的 `Content-Security-Policy` 响应头。
pub(crate) fn apply_csp_nonce_header(
    headers: &mut HeaderMap,
    template: Option<&str>,
    nonce: Option<&str>,
) {
    let (Some(template), Some(nonce)) = (template, nonce) else {
        return;
    };
    if !is_safe_nonce(nonce) {
        return;
    }
    match headers.entry(CONTENT_SECURITY_POLICY) {
        Entry::Occupied(mut existing) => {
            for value in existing.iter_mut() {
                if let Ok(csp) = value.to_str() {
                    let updated = inject_csp_nonce(csp, nonce);
                    if let Ok(header) = HeaderValue::from_str(&updated) {
                        *value = header;
                    }
                }
            }
        }
        Entry::Vacant(slot) => {
            let rendered = inject_csp_nonce(template, nonce);
            if let Ok(header) = HeaderValue::from_str(&rendered) {
                slot.insert(header);
            }
        }
    }
}

fn append_script_nonce(existing: &[&str], nonce_token: &str) -> String {
    let replace_none =
        existing.is_empty() || (existing.len() == 1 && existing[0].eq_ignore_ascii_case("'none'"));
    let mut sources: Vec<&str> = if replace_none {
        Vec::new()
    } else {
        existing.to_vec()
    };
    if !sources
        .iter()
        .any(|source| source.eq_ignore_ascii_case(nonce_token))
    {
        sources.push(nonce_token);
    }
    let mut directive = String::from("script-src");
    for source in sources {
        directive.push(' ');
        directive.push_str(source);
    }
    directive
}

fn is_safe_nonce(nonce: &str) -> bool {
    !nonce.is_empty()
        && nonce.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'+' | b'/' | b'=')
        })
}
