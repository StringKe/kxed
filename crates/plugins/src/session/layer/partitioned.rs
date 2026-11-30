use axum::http::header::SET_COOKIE;
use axum::http::HeaderValue;
use axum::response::Response;

/// `tower-sessions 0.15` 未暴露 CHIPS `Partitioned` 选项，出站统一为匹配的会话 `Set-Cookie` 补齐 `; Partitioned`（以及清除 Cookie 缺失的 `; Secure`）。
pub(crate) fn ensure_partitioned(response: &mut Response, cookie_name: &str) {
    if !response.headers().contains_key(SET_COOKIE) {
        return;
    }
    let mut changed = false;
    let updated: Vec<HeaderValue> = response
        .headers()
        .get_all(SET_COOKIE)
        .iter()
        .map(|value| match patch_partitioned(value, cookie_name) {
            Some(patched) => {
                changed = true;
                patched
            }
            None => value.clone(),
        })
        .collect();
    if !changed {
        return;
    }
    let headers = response.headers_mut();
    headers.remove(SET_COOKIE);
    for value in updated {
        headers.append(SET_COOKIE, value);
    }
}

fn patch_partitioned(value: &HeaderValue, cookie_name: &str) -> Option<HeaderValue> {
    let text = value.to_str().ok()?;
    let mut parts = text.split(';');
    let (name, _) = parts.next()?.split_once('=')?;
    if name.trim() != cookie_name {
        return None;
    }
    let mut has_secure = false;
    let mut has_partitioned = false;
    for attr in parts {
        let attr = attr.trim();
        if attr.eq_ignore_ascii_case("secure") {
            has_secure = true;
        } else if attr.eq_ignore_ascii_case("partitioned") {
            has_partitioned = true;
        }
    }
    if has_secure && has_partitioned {
        return None;
    }
    let mut patched = String::with_capacity(text.len() + 21);
    patched.push_str(text);
    if !has_secure {
        patched.push_str("; Secure");
    }
    if !has_partitioned {
        patched.push_str("; Partitioned");
    }
    HeaderValue::from_str(&patched).ok()
}
