//! 多站点路由、泛域名参数提取、声明式重定向、`RawRequestUri` 与 `SitePolicy` 端到端集成测试。

use super::transport_limits::transport_config;
use kxed::prelude::*;
use kxed_core::testing::EVENT_LIMIT;
use std::net::SocketAddr;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn raw_http(
    addr: SocketAddr,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> (u16, Vec<(String, String)>, String) {
    let mut stream = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let mut request = format!("{method} {path} HTTP/1.1\r\n");
    for (name, value) in headers {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    if !body.is_empty() {
        request.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    request.push_str("Connection: close\r\n\r\n");
    request.push_str(body);
    stream.write_all(request.as_bytes()).await.expect("write");
    let mut bytes = Vec::new();
    let _ = tokio::time::timeout(EVENT_LIMIT, stream.read_to_end(&mut bytes)).await;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let (head, payload) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let mut lines = head.lines();
    let status = lines
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse().ok())
        .unwrap_or_else(|| panic!("invalid HTTP response: {text:?}"));
    let parsed_headers = lines
        .filter_map(|line| {
            let (name, value) = line.split_once(':')?;
            Some((name.trim().to_ascii_lowercase(), value.trim().to_owned()))
        })
        .collect();
    (status, parsed_headers, payload.to_owned())
}

fn header_values<'a>(headers: &'a [(String, String)], name: &str) -> Vec<&'a str> {
    headers
        .iter()
        .filter(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hosts_host_pattern_host_redirect_and_raw_request_uri_end_to_end() {
    let nested = kxed::http::CoreRouter::new().route(
        "/items/{id}",
        kxed::http::router::get(
            |raw: RawRequestUri| async move { raw.path_and_query().to_owned() },
        ),
    );
    let running = App::new()
        .config(transport_config(&[]))
        .routes(|router| {
            router
                .get("/default-only", || async { "default-only" })
                .get("/raw/{id}", |raw: RawRequestUri| async move {
                    let canonical = raw.require_canonical_path()?;
                    Ok::<String, AppErr>(format!("{}|{}", raw.path_and_query(), canonical))
                })
                .get("/files/{*rest}", |raw: RawRequestUri| async move {
                    let canonical = raw.require_canonical_path()?;
                    Ok::<String, AppErr>(canonical.into_owned())
                })
                .nest_http("/nested", nested)
                .hosts(&["alpha.multi.test", "beta.multi.test"], |shared| {
                    shared.get("/shared", || async { "shared-hosts" });
                })
                .host_pattern("{slug}.{role}.edge.test", |edge| {
                    edge.get("/whoami", |params: HostCaptures| async move {
                        format!(
                            "{}:{}",
                            params.get("slug").unwrap_or("-"),
                            params.get("role").unwrap_or("-")
                        )
                    });
                })
                .host_redirect("www.site.test", "site.test", StatusCode::MOVED_PERMANENTLY);
        })
        .start()
        .await
        .expect("app start");
    let addr = running.http_addr();

    // Router::hosts 多域名共享且严格隔离默认树。
    for host in ["alpha.multi.test", "BETA.MULTI.TEST:8080"] {
        let (status, _, body) = raw_http(addr, "GET", "/shared", &[("Host", host)], "").await;
        assert_eq!((status, body.as_str()), (200, "shared-hosts"), "{host}");
        let (isolated, _, _) = raw_http(addr, "GET", "/default-only", &[("Host", host)], "").await;
        assert_eq!(isolated, 404, "{host}");
    }
    let (status, _, _) = raw_http(addr, "GET", "/shared", &[("Host", "other.test")], "").await;
    assert_eq!(status, 404);

    // Router::host_pattern 提取命名主机参数并严格隔离默认树。
    let (status, _, body) = raw_http(
        addr,
        "GET",
        "/whoami",
        &[("Host", "acme.admin.edge.test")],
        "",
    )
    .await;
    assert_eq!((status, body.as_str()), (200, "acme:admin"));
    let (isolated, _, _) = raw_http(
        addr,
        "GET",
        "/default-only",
        &[("Host", "acme.admin.edge.test")],
        "",
    )
    .await;
    assert_eq!(isolated, 404);

    // Router::host_redirect 返回 301、保留编码路径与查询串且零 Set-Cookie。
    let (status, headers, _) = raw_http(
        addr,
        "GET",
        "/docs/a%20b?k=1%2B2&v=%2F",
        &[("Host", "www.site.test")],
        "",
    )
    .await;
    assert_eq!(status, 301);
    assert_eq!(
        header_values(&headers, "location"),
        vec!["http://site.test/docs/a%20b?k=1%2B2&v=%2F"]
    );
    assert!(header_values(&headers, "set-cookie").is_empty());

    // RawRequestUri 在直接路由与嵌套路由均保留原始编码并拦截穿越与编码斜杠。
    let (status, _, body) = raw_http(
        addr,
        "GET",
        "/raw/a%20b?q=1%2B1",
        &[("Host", "other.test")],
        "",
    )
    .await;
    assert_eq!(
        (status, body.as_str()),
        (200, "/raw/a%20b?q=1%2B1|/raw/a b")
    );
    let (status, _, body) = raw_http(
        addr,
        "GET",
        "/nested/items/a%20b?q=1%2B1",
        &[("Host", "other.test")],
        "",
    )
    .await;
    assert_eq!(
        (status, body.as_str()),
        (200, "/nested/items/a%20b?q=1%2B1")
    );
    for bad in ["/files/../secret", "/files/%2e%2e/secret", "/files/a%2Fb"] {
        let (status, _, _) = raw_http(addr, "GET", bad, &[("Host", "other.test")], "").await;
        assert_eq!(status, 400, "{bad}");
    }

    running.shutdown().await.expect("shutdown");
}

#[cfg(all(feature = "security", feature = "session"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn site_policy_integrates_with_security_and_session_end_to_end() {
    use kxed::plugins::security::SecurityPlugin;
    use kxed::plugins::session::{CSRF_HEADER, CsrfToken, Session, SessionPlugin};
    use kxed::serde_json::json;

    let running = App::new()
        .config(transport_config(&[("session.always_save", json!(true))]))
        .plugin(SecurityPlugin::new())
        .plugin(SessionPlugin::new())
        .routes(|router| {
            router
                .get("/home", |session: Session| async move {
                    session.insert("seen", true).await.unwrap();
                    "home"
                })
                .post("/default-write", || async { "default-write" })
                .group("/seo", |seo| {
                    seo.with_site_policy(SitePolicy::new().with_stateless_session())
                        .get("/page", || async { "seo-ok" });
                })
                .host_redirect("www.site.test", "site.test", StatusCode::MOVED_PERMANENTLY)
                .host("mini.app.test", |mini| {
                    mini.with_site_policy(
                        SitePolicy::new()
                            .with_session_cookie(SiteSessionCookieOverride::partitioned_iframe())
                            .with_frame_ancestors(["https://web.telegram.org"])
                            .with_csrf(SiteCsrfPolicy::SynchronizerToken),
                    )
                    .get("/csrf", |CsrfToken(token): CsrfToken| async move { token })
                    .post("/submit", || async { "submitted" });
                });
        })
        .start()
        .await
        .expect("app start");
    let addr = running.http_addr();

    // 默认路径正常签发会话 Cookie，而 /seo 无状态分组与 host_redirect 零 Set-Cookie。
    let (status, home_headers, _) =
        raw_http(addr, "GET", "/home", &[("Host", "app.test")], "").await;
    assert_eq!(status, 200);
    let home_cookies = header_values(&home_headers, "set-cookie");
    assert_eq!(home_cookies.len(), 1, "{home_cookies:?}");
    assert!(!home_cookies[0].contains("Partitioned"), "{home_cookies:?}");
    let home_cookie_pair = home_cookies[0].split(';').next().unwrap();

    let (status, seo_headers, body) = raw_http(
        addr,
        "GET",
        "/seo/page",
        &[("Host", "app.test"), ("Cookie", home_cookie_pair)],
        "",
    )
    .await;
    assert_eq!((status, body.as_str()), (200, "seo-ok"));
    assert!(
        header_values(&seo_headers, "set-cookie").is_empty(),
        "{seo_headers:?}"
    );

    let (status, redir_headers, _) = raw_http(
        addr,
        "GET",
        "/go/a%20b?x=1%2B2",
        &[("Host", "www.site.test")],
        "",
    )
    .await;
    assert_eq!(status, 301);
    assert_eq!(
        header_values(&redir_headers, "location"),
        vec!["http://site.test/go/a%20b?x=1%2B2"]
    );
    assert!(
        header_values(&redir_headers, "set-cookie").is_empty(),
        "{redir_headers:?}"
    );

    // mini.app.test 验证 CHIPS Cookie、CSP frame-ancestors 与跨站 SynchronizerToken CSRF。
    let (status, mini_headers, token) =
        raw_http(addr, "GET", "/csrf", &[("Host", "mini.app.test")], "").await;
    assert_eq!(status, 200);
    assert_eq!(token.len(), 64, "{token:?}");

    let mini_cookies = header_values(&mini_headers, "set-cookie");
    assert_eq!(mini_cookies.len(), 1, "{mini_cookies:?}");
    let set_cookie = mini_cookies[0];
    assert!(set_cookie.contains("SameSite=None"), "{set_cookie}");
    assert!(set_cookie.contains("Secure"), "{set_cookie}");
    assert!(set_cookie.contains("Partitioned"), "{set_cookie}");

    let csp = header_values(&mini_headers, "content-security-policy");
    assert!(
        csp.iter()
            .any(|value| value.contains("frame-ancestors 'self' https://web.telegram.org")),
        "{csp:?}"
    );

    let cookie_pair = set_cookie
        .split(';')
        .next()
        .expect("cookie name=value")
        .trim();

    let (status, _, _) = raw_http(
        addr,
        "POST",
        "/submit",
        &[
            ("Host", "mini.app.test"),
            ("Cookie", cookie_pair),
            ("Sec-Fetch-Site", "cross-site"),
            ("Origin", "http://mini.app.test"),
        ],
        "",
    )
    .await;
    assert_eq!(status, 403, "missing X-CSRF-Token must be rejected");

    let (status, _, body) = raw_http(
        addr,
        "POST",
        "/submit",
        &[
            ("Host", "mini.app.test"),
            ("Cookie", cookie_pair),
            ("Sec-Fetch-Site", "cross-site"),
            ("Origin", "http://mini.app.test"),
            (CSRF_HEADER, &token),
        ],
        "",
    )
    .await;
    assert_eq!((status, body.as_str()), (200, "submitted"));

    let (status, _, _) = raw_http(
        addr,
        "POST",
        "/default-write",
        &[
            ("Host", "app.test"),
            ("Sec-Fetch-Site", "cross-site"),
            ("Origin", "http://app.test"),
        ],
        "",
    )
    .await;
    assert_eq!(status, 403, "default site still enforces stateless CSRF");

    running.shutdown().await.expect("shutdown");
}
