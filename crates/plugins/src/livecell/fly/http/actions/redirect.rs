use super::super::protected;
use super::Words;
use axum::{
    http::HeaderMap,
    response::{IntoResponse, Redirect, Response},
};

pub(super) fn redirect(path: &str) -> Response {
    protected(Redirect::to(path).into_response())
}

/// 表单 POST 登录/2FA 挑战成功后的跳转：同源继续返回 303，
/// 跨端口/跨子域返回 200 同源跳转页（`<meta http-equiv="refresh">`）以避开严格 CSP `form-action 'self'`。
pub(super) fn post_login_redirect(
    target: &str,
    headers: &HeaderMap,
    request_scheme: Option<kxed_core::RequestScheme>,
    words: &Words,
) -> Response {
    if !is_cross_origin(target, headers, request_scheme) {
        return redirect(target);
    }
    cross_origin_refresh_page(target, words)
}

fn is_cross_origin(
    target: &str,
    headers: &HeaderMap,
    request_scheme: Option<kxed_core::RequestScheme>,
) -> bool {
    let trimmed = target.trim();
    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
        return false;
    }
    let Ok(uri) = axum::http::Uri::try_from(trimmed) else {
        return true;
    };
    let Some(target_scheme) = uri.scheme_str().map(str::to_ascii_lowercase) else {
        return true;
    };
    let Some(authority) = uri.authority() else {
        return true;
    };
    let target_host = authority.host().to_ascii_lowercase();
    let target_port =
        authority
            .port_u16()
            .unwrap_or(if target_scheme == "https" { 443 } else { 80 });

    let Some(raw_host) = headers
        .get(axum::http::header::HOST)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|host| !host.is_empty())
    else {
        return true;
    };
    let Ok(req_authority) = raw_host.parse::<axum::http::uri::Authority>() else {
        return true;
    };
    let req_scheme = request_scheme
        .map(|s| match s {
            kxed_core::RequestScheme::Https => "https".to_owned(),
            kxed_core::RequestScheme::Http => "http".to_owned(),
        })
        .or_else(|| {
            headers
                .get("x-forwarded-proto")
                .and_then(|value| value.to_str().ok())
                .and_then(|raw| raw.split(',').next())
                .map(|proto| proto.trim().to_ascii_lowercase())
                .filter(|proto| proto == "http" || proto == "https")
        })
        .unwrap_or_else(|| target_scheme.clone());
    let req_host = req_authority.host().to_ascii_lowercase();
    let req_port = req_authority
        .port_u16()
        .unwrap_or(if req_scheme == "https" { 443 } else { 80 });

    target_scheme != req_scheme || target_host != req_host || target_port != req_port
}

fn cross_origin_refresh_page(target: &str, words: &Words) -> Response {
    let lang = escape_html_attr(words.locale().as_str());
    let dir = escape_html_attr(words.locale().direction().as_str());
    let href = escape_html_attr(target);
    let (title, hint, action) = if words.locale().as_str().starts_with("zh") {
        ("正在跳转…", "登录成功，正在跳转到目标页面。", "立即跳转")
    } else {
        (
            "Redirecting…",
            "Signed in. Redirecting to the destination.",
            "Continue",
        )
    };
    let html = format!(
        "<!DOCTYPE html><html lang=\"{lang}\" dir=\"{dir}\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><meta http-equiv=\"refresh\" content=\"0;url={href}\"><title>{title}</title></head><body><p>{hint} <a href=\"{href}\">{action}</a></p></body></html>"
    );
    protected(axum::response::Html(html).into_response())
}

fn escape_html_attr(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

pub(in crate::livecell::fly::http) fn attach_cookie(
    mut response: Response,
    cookie: Option<axum::http::HeaderValue>,
) -> Response {
    if let Some(value) = cookie {
        response
            .headers_mut()
            .append(axum::http::header::SET_COOKIE, value);
    }
    response
}

#[cfg(test)]
mod tests {
    use super::{is_cross_origin, post_login_redirect};
    use crate::livecell::fly::http::words::Words;
    use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
    use http_body_util::BodyExt;

    #[test]
    fn cross_origin_detection_handles_relative_same_origin_and_cross_port() {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, HeaderValue::from_static("127.0.0.1:18000"));

        assert!(!is_cross_origin("/admin", &headers, None));
        assert!(!is_cross_origin(
            "http://127.0.0.1:18000/admin",
            &headers,
            Some(kxed_core::RequestScheme::Http)
        ));
        assert!(is_cross_origin(
            "http://127.0.0.1:18040/admin",
            &headers,
            Some(kxed_core::RequestScheme::Http)
        ));
        assert!(is_cross_origin(
            "https://spoke.example.com/admin",
            &headers,
            Some(kxed_core::RequestScheme::Https)
        ));
    }

    #[tokio::test]
    async fn post_login_redirect_uses_200_meta_refresh_for_cross_origin_and_303_for_same_origin() {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, HeaderValue::from_static("127.0.0.1:18000"));
        let words = Words::english();

        let same = post_login_redirect("/admin", &headers, None, &words);
        assert_eq!(same.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            same.headers()
                .get(header::LOCATION)
                .and_then(|v| v.to_str().ok()),
            Some("/admin")
        );

        let cross = post_login_redirect(
            "http://127.0.0.1:18040/admin?tab=1&next=2",
            &headers,
            Some(kxed_core::RequestScheme::Http),
            &words,
        );
        assert_eq!(cross.status(), StatusCode::OK);
        assert!(cross.headers().get(header::LOCATION).is_none());
        let body = cross.into_body().collect().await.unwrap().to_bytes();
        let html = String::from_utf8(body.to_vec()).unwrap();
        assert!(
            html.contains(
                r#"<meta http-equiv="refresh" content="0;url=http://127.0.0.1:18040/admin?tab=1&amp;next=2">"#
            ),
            "{html}"
        );
        assert!(
            html.contains(r#"<a href="http://127.0.0.1:18040/admin?tab=1&amp;next=2">"#),
            "{html}"
        );
        assert!(!html.contains("<script"), "{html}");
    }
}
