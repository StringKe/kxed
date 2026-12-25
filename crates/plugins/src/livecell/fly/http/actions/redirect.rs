use super::super::protected;
use super::Words;
use kxed_core::http::HeaderMap;
use kxed_core::http::response::{IntoResponse, Redirect, Response};

pub(in crate::livecell::fly::http) fn redirect(path: &str) -> Response {
    protected(Redirect::to(path).into_response())
}

/// 表单 POST 登录/2FA 挑战成功后的跳转：同源继续返回 303，
/// 跨端口/跨子域返回 200 同源跳转页（`<meta http-equiv="refresh">`）以避开严格 CSP `form-action 'self'`。
pub(in crate::livecell::fly::http) fn post_login_redirect(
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
    let Ok(uri) = kxed_core::http::Uri::try_from(trimmed) else {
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
        .get(kxed_core::http::header::HOST)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|host| !host.is_empty())
    else {
        return true;
    };
    let Ok(req_authority) = raw_host.parse::<kxed_core::http::uri::Authority>() else {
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
    use kxed_livecell::{HeadTag, sdui::icons};
    use kxed_view::prelude::*;

    let title = words.t("fly-account-redirect-title");
    let heading = words.t("fly-account-redirect-heading");
    let detail = words.t("fly-account-redirect-detail");
    let progress = words.t("fly-account-redirect-progress");
    let action = words.t("fly-account-redirect-action");
    let refresh_content = format!("0;url={target}");
    let target_owned = target.to_owned();
    let body = super::super::status::RenderedFragment::render(view! {
        <section class="kxed-account-redirect" role="status" aria-live="polite">
            <div class="kxed-account-redirect-icon" aria-hidden="true">
                {icons::check_circle()}
            </div>
            <div class="kxed-account-redirect-copy">
                <h1 class="kxed-account-redirect-heading">{heading.as_str()}</h1>
                <p class="kxed-account-redirect-detail">{detail.as_str()}</p>
            </div>
            <div class="kxed-account-redirect-status">
                <span class="kxed-account-redirect-spinner" aria-hidden="true"></span>
                <span>{progress.as_str()}</span>
            </div>
            <div class="kxed-account-redirect-actions">
                <a href={target_owned.as_str()} class="kxed-button kxed-color-primary">{action.as_str()}</a>
            </div>
        </section>
    });
    let page = words
        .page(title)
        .headless()
        .head(HeadTag::meta_http_equiv("refresh", refresh_content))
        .child(body);
    let html = words.render_account_page(page, "");
    protected(kxed_core::http::response::Html(html).into_response())
}

pub(in crate::livecell::fly::http) fn attach_cookie(
    mut response: Response,
    cookie: Option<kxed_core::http::HeaderValue>,
) -> Response {
    if let Some(value) = cookie {
        response
            .headers_mut()
            .append(kxed_core::http::header::SET_COOKIE, value);
    }
    response
}

#[cfg(test)]
mod tests {
    use super::{is_cross_origin, post_login_redirect};
    use crate::livecell::fly::http::words::Words;
    use http_body_util::BodyExt;
    use kxed_core::http::{HeaderMap, HeaderValue, StatusCode, header};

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
        assert_eq!(
            cross
                .headers()
                .get(header::CACHE_CONTROL)
                .and_then(|v| v.to_str().ok()),
            Some("no-store")
        );
        assert_eq!(
            cross
                .headers()
                .get(header::REFERRER_POLICY)
                .and_then(|v| v.to_str().ok()),
            Some("same-origin")
        );
        let body = cross.into_body().collect().await.unwrap().to_bytes();
        let html = String::from_utf8(body.to_vec()).unwrap();
        assert!(
            html.contains(
                r#"<meta http-equiv="refresh" content="0;url=http://127.0.0.1:18040/admin?tab=1&amp;next=2">"#
            ),
            "{html}"
        );
        assert!(
            html.contains(
                r#"<a href="http://127.0.0.1:18040/admin?tab=1&amp;next=2" class="kxed-button kxed-color-primary""#
            ),
            "{html}"
        );
        assert!(html.contains("kxed-account-page"), "{html}");
        assert!(html.contains("kxed-simple-page-panel"), "{html}");
        assert!(html.contains("kxed-account-redirect-icon"), "{html}");
        assert!(html.contains("kxed-account-redirect-spinner"), "{html}");
        assert!(html.contains("Signed in"), "{html}");
        assert!(
            html.contains("Redirecting you to the destination."),
            "{html}"
        );
        assert!(html.contains("Continue"), "{html}");
        assert!(!html.contains("<script"), "{html}");
    }

    #[tokio::test]
    async fn cross_origin_refresh_page_supports_locales_rtl_and_escapes_target() {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, HeaderValue::from_static("127.0.0.1:18000"));
        let target = r#"http://127.0.0.1:18040/admin?q="a"&x=<1>"#;

        let zh_resp = post_login_redirect(
            target,
            &headers,
            Some(kxed_core::RequestScheme::Http),
            &Words::chinese(),
        );
        assert_eq!(zh_resp.status(), StatusCode::OK);
        let zh_html = String::from_utf8(
            zh_resp
                .into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes()
                .to_vec(),
        )
        .unwrap();
        assert!(zh_html.contains(r#"lang="zh-CN""#), "{zh_html}");
        assert!(zh_html.contains(r#"dir="ltr""#), "{zh_html}");
        assert!(zh_html.contains("登录成功"), "{zh_html}");
        assert!(
            zh_html.contains("正在跳转到目标页面，请稍候。"),
            "{zh_html}"
        );
        assert!(zh_html.contains("立即跳转"), "{zh_html}");
        assert!(
            zh_html.contains(
                r#"content="0;url=http://127.0.0.1:18040/admin?q=&quot;a&quot;&amp;x=&lt;1&gt;""#
            ),
            "{zh_html}"
        );
        assert!(
            zh_html
                .contains(r#"href="http://127.0.0.1:18040/admin?q=&quot;a&quot;&amp;x=&lt;1&gt;""#),
            "{zh_html}"
        );

        let ar_words = Words::from_language(kxed_livecell::Language::from(
            kxed_livecell::Locale::parse("ar").expect("valid ar locale"),
        ));
        let ar_resp = post_login_redirect(
            "https://spoke.example.com/admin",
            &headers,
            Some(kxed_core::RequestScheme::Https),
            &ar_words,
        );
        let ar_html = String::from_utf8(
            ar_resp
                .into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes()
                .to_vec(),
        )
        .unwrap();
        assert!(ar_html.contains(r#"lang="ar""#), "{ar_html}");
        assert!(ar_html.contains(r#"dir="rtl""#), "{ar_html}");
        assert!(ar_html.contains("Signed in"), "{ar_html}");
    }
}
