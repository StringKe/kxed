//! 请求期 Host/Locale 作用域透传与安全的 `/{locale}` 路径前缀剥离（同步核验线缆路径防编码绕过）。

use axum::extract::Request;
use axum::http::header::HOST;
use kxed_core::{RequestContext, TrustedForwardedHost, parse_authority};
use kxed_web_site::SitePolicy;
use std::cell::RefCell;

/// 解析当前请求用于路径作用域匹配的主机名：优先采信 `TrustedForwardedHost`，其次读取 `Host` 头或 URI authority。
pub(super) fn resolve_request_host(request: &Request) -> Option<String> {
    if let Some(forwarded) = TrustedForwardedHost::from_extensions(request.extensions()) {
        return Some(forwarded.host_without_port().to_owned());
    }
    let mut values = request.headers().get_all(HOST).iter();
    let header_host = match (values.next(), values.next()) {
        (Some(value), None) => value
            .to_str()
            .ok()
            .and_then(|text| parse_authority(text).ok())
            .map(|(host, _)| host),
        (None, _) => None,
        (Some(_), Some(_)) => return None,
    };
    header_host.or_else(|| {
        request
            .uri()
            .authority()
            .and_then(|auth| parse_authority(auth.as_str()).ok())
            .map(|(host, _)| host)
    })
}

/// 收集当前站点或全局 `I18nPlugin` 声明的合法语言标签集合，供 `/{locale}` 前缀剥离使用。
pub(super) fn resolve_allowed_locales(
    site_policy: Option<&std::sync::Arc<SitePolicy>>,
    context: &RequestContext,
) -> Option<Vec<String>> {
    if let Some(policy) = site_policy {
        let mut locales = policy.locale.supported_locales.clone();
        if let Some(default) = &policy.locale.default_locale {
            if !locales.iter().any(|l| l.eq_ignore_ascii_case(default)) {
                locales.push(default.clone());
            }
        }
        if !locales.is_empty() {
            return Some(locales);
        }
    }
    #[cfg(feature = "i18n")]
    if let Some(setup) = context.app_state().get::<crate::i18n::LanguageSetup>() {
        let locales: Vec<String> = setup
            .supported()
            .iter()
            .map(|locale| locale.as_str().to_owned())
            .collect();
        if !locales.is_empty() {
            return Some(locales);
        }
    }
    #[cfg(not(feature = "i18n"))]
    let _ = context;
    None
}

struct ActiveScope {
    host: Option<String>,
    locales: Option<Vec<String>>,
}

thread_local! {
    static REQUEST_SCOPE: RefCell<Option<ActiveScope>> = const { RefCell::new(None) };
}

struct ScopeGuard(Option<ActiveScope>);

impl Drop for ScopeGuard {
    fn drop(&mut self) {
        let previous = self.0.take();
        REQUEST_SCOPE.with(|slot| {
            *slot.borrow_mut() = previous;
        });
    }
}

/// 在同步路径策略判定期间绑定当前请求的规范化 Host 与站点支持语言集合，离开作用域自动恢复。
pub(super) fn with_request_scope<R>(
    host: Option<&str>,
    locales: Option<&[String]>,
    f: impl FnOnce() -> R,
) -> R {
    let previous = REQUEST_SCOPE.with(|slot| {
        slot.borrow_mut().replace(ActiveScope {
            host: host.map(str::to_owned),
            locales: locales.map(<[String]>::to_vec),
        })
    });
    let _guard = ScopeGuard(previous);
    f()
}

pub(super) fn current_request_scope() -> (Option<String>, Option<Vec<String>>) {
    REQUEST_SCOPE.with(|slot| match slot.borrow().as_ref() {
        Some(scope) => (scope.host.clone(), scope.locales.clone()),
        None => (None, None),
    })
}

/// 若 `wire_path` 与 `canonical_path` 均以同一字面 `/{locale}` 段开头（禁止百分号编码伪装），则剥离该语言段返回剩余路径对。
pub(super) fn strip_locale_prefix<'a>(
    wire_path: &'a str,
    canonical_path: &'a str,
    allowed_locales: Option<&[String]>,
) -> Option<(&'a str, &'a str)> {
    let canonical_trimmed = canonical_path.strip_prefix('/')?;
    let (segment, canonical_rest) = match canonical_trimmed.split_once('/') {
        Some((seg, tail)) => (seg, Some(tail)),
        None => (canonical_trimmed, None),
    };
    if segment.is_empty() {
        return None;
    }
    let allowed = match allowed_locales {
        Some(list) if !list.is_empty() => list
            .iter()
            .any(|candidate| candidate.eq_ignore_ascii_case(segment)),
        _ => is_bcp47_locale_prefix(segment),
    };
    if !allowed {
        return None;
    }
    // 线缆路径必须按完全一致的字面前缀开头，防止 `/%65n/login` 等百分号伪装借道。
    let wire_after_slash = wire_path.strip_prefix('/')?;
    let wire_after_seg = wire_after_slash.strip_prefix(segment)?;
    let wire_rest = match wire_after_seg {
        "" => "/",
        rest if rest.starts_with('/') => rest,
        _ => return None,
    };
    let canonical_stripped = match canonical_rest {
        Some(tail) if !tail.is_empty() => &canonical_path[1 + segment.len()..],
        _ => "/",
    };
    Some((wire_rest, canonical_stripped))
}

fn is_bcp47_locale_prefix(segment: &str) -> bool {
    if !segment.contains('-') {
        return is_iso639_1_language(segment);
    }
    let mut parts = segment.split('-');
    let Some(language) = parts.next() else {
        return false;
    };
    if !((2..=3).contains(&language.len()) && language.bytes().all(|b| b.is_ascii_alphabetic())) {
        return false;
    }
    let mut subtags = parts.peekable();
    if subtags.peek().is_none() {
        return false;
    }
    let mut has_script = false;
    let mut has_region = false;
    for subtag in subtags {
        let len = subtag.len();
        let all_alpha = subtag.bytes().all(|b| b.is_ascii_alphabetic());
        let all_digit = subtag.bytes().all(|b| b.is_ascii_digit());
        if !has_script && !has_region && len == 4 && all_alpha {
            has_script = true;
        } else if !has_region && ((len == 2 && all_alpha) || (len == 3 && all_digit)) {
            has_region = true;
        } else {
            return false;
        }
    }
    has_script || has_region
}

fn is_iso639_1_language(segment: &str) -> bool {
    if segment.len() != 2 || !segment.bytes().all(|b| b.is_ascii_alphabetic()) {
        return false;
    }
    let lower = [
        segment.as_bytes()[0].to_ascii_lowercase(),
        segment.as_bytes()[1].to_ascii_lowercase(),
    ];
    matches!(
        &lower,
        b"af"
            | b"am"
            | b"ar"
            | b"az"
            | b"be"
            | b"bg"
            | b"bn"
            | b"bs"
            | b"ca"
            | b"cs"
            | b"cy"
            | b"da"
            | b"de"
            | b"el"
            | b"en"
            | b"es"
            | b"et"
            | b"eu"
            | b"fa"
            | b"fi"
            | b"fr"
            | b"ga"
            | b"gl"
            | b"he"
            | b"hi"
            | b"hr"
            | b"hu"
            | b"hy"
            | b"id"
            | b"is"
            | b"it"
            | b"ja"
            | b"ka"
            | b"kk"
            | b"km"
            | b"ko"
            | b"lo"
            | b"lt"
            | b"lv"
            | b"mk"
            | b"mn"
            | b"ms"
            | b"mt"
            | b"my"
            | b"nb"
            | b"ne"
            | b"nl"
            | b"no"
            | b"pl"
            | b"pt"
            | b"ro"
            | b"ru"
            | b"si"
            | b"sk"
            | b"sl"
            | b"sq"
            | b"sr"
            | b"sv"
            | b"sw"
            | b"ta"
            | b"te"
            | b"th"
            | b"tl"
            | b"tr"
            | b"uk"
            | b"ur"
            | b"uz"
            | b"vi"
            | b"zh"
    )
}
