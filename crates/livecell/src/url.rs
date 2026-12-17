//! URL 出口的统一判定：Redirect、远程资产与 Link 的 href 是同一类外发链接，只有一处判定才不会出现某个出口漏掉 scheme 白名单。

pub(crate) fn is_content_addressed_asset(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("assets/") else {
        return false;
    };
    let Some((hash, path)) = rest.split_once('/') else {
        return false;
    };
    hash.len() == 16
        && hash
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        && !path.is_empty()
        && !path
            .chars()
            .any(|character| matches!(character, '\n' | '\r' | '\u{2028}' | '\u{2029}'))
}

/// 相对路径放行，显式 scheme 只放行 http 与 https：javascript:、data: 与 vbscript: 落进 href 或 Redirect 就是一次点击即执行。
pub fn is_safe_href(url: &str) -> bool {
    if url.chars().any(char::is_control) {
        return false;
    }
    // WHATWG URL parser 先剥掉首尾空格再认 scheme，判定必须看同一份输入。
    let url = url.trim_matches(' ');
    if let Some(authority) = url.strip_prefix("//") {
        return valid_authority(authority);
    }
    let Some(colon) = explicit_scheme_end(url) else {
        return true;
    };
    let scheme = &url[..colon];
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return false;
    }
    url[colon + 1..]
        .strip_prefix("//")
        .is_some_and(valid_authority)
}

/// `<img src>` 的判定：在 `is_safe_href` 之上放行 `data:image/`。`<img>` 里的图片（含 SVG）不执行脚本，点击也不导航，
/// 拒绝 `data:` 的理由（href 一点即执行）不适用；其他 `data:` 仍拒绝。应用 CSP 须允许 `img-src data:`。
pub fn is_safe_img_src(url: &str) -> bool {
    if is_safe_href(url) {
        return true;
    }
    let url = url.trim_matches(' ');
    !url.chars().any(char::is_control)
        && url.len() > "data:image/".len()
        && url.is_char_boundary("data:image/".len())
        && url[.."data:image/".len()].eq_ignore_ascii_case("data:image/")
}

fn explicit_scheme_end(url: &str) -> Option<usize> {
    let colon = url.find(':')?;
    if colon == 0
        || url[..colon]
            .bytes()
            .any(|byte| matches!(byte, b'/' | b'?' | b'#'))
    {
        return None;
    }
    let mut bytes = url[..colon].bytes();
    bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_alphabetic())
        .then_some(())?;
    bytes
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.'))
        .then_some(colon)
}

fn valid_authority(url: &str) -> bool {
    let authority = url.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() || authority.bytes().any(|byte| byte.is_ascii_whitespace()) {
        return false;
    }
    let host_port = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    if host_port.starts_with('[') {
        let Some(close) = host_port.find(']') else {
            return false;
        };
        return close != 1 && valid_port_suffix(&host_port[close + 1..]);
    }
    if host_port.is_empty()
        || host_port.bytes().any(|byte| matches!(byte, b'[' | b']'))
        || host_port.matches(':').count() > 1
    {
        return false;
    }
    let (host, port) = host_port.rsplit_once(':').unwrap_or((host_port, ""));
    !host.is_empty() && (port.is_empty() || port.bytes().all(|byte| byte.is_ascii_digit()))
}

fn valid_port_suffix(suffix: &str) -> bool {
    suffix.is_empty()
        || suffix
            .strip_prefix(':')
            .is_some_and(|port| port.bytes().all(|byte| byte.is_ascii_digit()))
}
