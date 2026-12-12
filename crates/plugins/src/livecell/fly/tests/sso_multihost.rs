use super::service::Directory;
use super::sso::{b64_key, cookie_pair, csrf_of, send};
use crate::auth::{AuthPlugin, MemoryAuthStore};
use crate::livecell::{FlyAccountPlugin, FlyAccounts, FlySsoConfig, LivecellPlugin};
use crate::session::SessionPlugin;
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::Router;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::SecretString;
use kxed_livecell::fly::Panel;
use kxed_livecell::{LiveComponent, RenderCtx, RenderSink};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use std::sync::Arc;

struct WorkPage;

impl LiveComponent for WorkPage {
    fn render(&self, _: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_static("multihost-workbench");
    }
}

async fn boot_app(
    slug: &str,
    key_byte: u8,
    store: Arc<MemoryAuthStore>,
    directory: Arc<Directory>,
    sso: FlySsoConfig,
) -> (RunningPluginHarness, Router) {
    let livecell = LivecellPlugin::new();
    let accounts = Arc::new(FlyAccounts::new("/account", "/admin/work", directory).unwrap());
    Panel::new("admin", "/admin", accounts.clone())
        .page("work", "Workbench", || WorkPage)
        .register(&livecell.runtime())
        .unwrap();
    let app_key = b64_key(key_byte);
    let running = PluginHarness::new()
        .config_override("app.slug", slug)
        .config_override("app.key", app_key.as_str())
        .config_override("audit.actor_id_type", "varchar")
        .config_override("session.backend", "cookie")
        .config_override("session.cookie.secure", false)
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(store, accounts.clone())
                .with_sessions(),
        )
        .plugin(FlyAccountPlugin::new(accounts).with_sso(sso))
        .plugin(livecell)
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    let router = running.http().unwrap();
    (running, router)
}

fn login_form(csrf: &str) -> String {
    let encoded = utf8_percent_encode(csrf, NON_ALPHANUMERIC);
    format!("csrf={encoded}&username=alice&password=correct-password")
}

#[test]
fn placeholder_expansion_supports_ipv4_domain_ipv6_and_blocks_unauthorized_host() {
    let sso = FlySsoConfig::enabled()
        .with_login_url("{scheme}://{host}:18000/account/login")
        .with_allowed_redirect_hosts(["127.0.0.1", "192.168.22.206", "*.corp.local", "::1"]);

    let make_headers = |host: Option<&str>, proto: Option<&str>| {
        let mut headers = HeaderMap::new();
        if let Some(host) = host {
            headers.insert(header::HOST, HeaderValue::from_str(host).unwrap());
        }
        if let Some(proto) = proto {
            headers.insert(
                HeaderName::from_static("x-forwarded-proto"),
                HeaderValue::from_str(proto).unwrap(),
            );
        }
        headers
    };

    assert_eq!(
        sso.resolve_login_url(&make_headers(Some("127.0.0.1:18100"), None), None)
            .as_deref(),
        Some("http://127.0.0.1:18000/account/login")
    );
    assert_eq!(
        sso.resolve_login_url(&make_headers(Some("192.168.22.206:18100"), None), None)
            .as_deref(),
        Some("http://192.168.22.206:18000/account/login")
    );
    // 仅当具备权威代理判定（RequestScheme::Https）时展开为 https；无权威方案时绝不盲信 x-forwarded-proto。
    assert_eq!(
        sso.resolve_login_url(
            &make_headers(Some("app.corp.local:18100"), Some("https")),
            Some(kxed_core::RequestScheme::Https)
        )
        .as_deref(),
        Some("https://app.corp.local:18000/account/login")
    );
    assert_eq!(
        sso.resolve_login_url(
            &make_headers(Some("app.corp.local:18100"), Some("https")),
            None
        )
        .as_deref(),
        Some("http://app.corp.local:18000/account/login")
    );
    assert_eq!(
        sso.resolve_login_url(&make_headers(Some("[::1]:18100"), None), None)
            .as_deref(),
        Some("http://[::1]:18000/account/login")
    );

    // 未授权 Host 与缺失/畸形 Host 绝不展开。
    assert!(sso
        .resolve_login_url(&make_headers(Some("evil.com:18100"), None), None)
        .is_none());
    assert!(sso
        .resolve_login_url(&make_headers(None, None), None)
        .is_none());
    assert!(sso
        .resolve_login_url(&make_headers(Some("127.0.0.1@evil.com"), None), None)
        .is_none());
}

#[tokio::test]
async fn spoke_login_url_placeholder_expands_per_host_and_rejects_unauthorized_hosts() {
    let store = Arc::new(MemoryAuthStore::new(256).unwrap());
    let directory = Arc::new(Directory::default());
    let shared_key = SecretString::from(b64_key(77));
    let spoke_sso = FlySsoConfig::enabled()
        .with_cookie_name("kxed_sso")
        .with_login_url("http://{host}:18000/account/login")
        .with_allowed_redirect_hosts(["127.0.0.1", "192.168.22.206", "app.corp.local", "::1"])
        .with_shared_key(shared_key);

    let (mut spoke_run, spoke) = boot_app("spoke", 2, store, directory, spoke_sso).await;

    for (req_host, expected_loc) in [
        (
            "127.0.0.1:18100",
            "http://127.0.0.1:18000/account/login?next=http%3A%2F%2F127.0.0.1%3A18100%2Fadmin%2Fwork",
        ),
        (
            "192.168.22.206:18100",
            "http://192.168.22.206:18000/account/login?next=http%3A%2F%2F192.168.22.206%3A18100%2Fadmin%2Fwork",
        ),
        (
            "app.corp.local:18100",
            "http://app.corp.local:18000/account/login?next=http%3A%2F%2Fapp.corp.local%3A18100%2Fadmin%2Fwork",
        ),
        (
            "[::1]:18100",
            "http://[::1]:18000/account/login?next=http%3A%2F%2F%5B%3A%3A1%5D%3A18100%2Fadmin%2Fwork",
        ),
    ] {
        let headers = [(header::ACCEPT, "text/html"), (header::HOST, req_host)];
        let (status, _, loc, _) =
            send(&spoke, "GET", "/admin/work", None, &headers, String::new()).await;
        assert_eq!(status, StatusCode::FOUND, "host={req_host}");
        assert_eq!(loc.as_deref(), Some(expected_loc), "host={req_host}");
    }

    // 未授权 Host 与缺失 Host：无论是受保护页还是直接访问 /account/login 均硬拦截 400，绝不展开未授权 Host。
    let evil_headers = [
        (header::ACCEPT, "text/html"),
        (header::HOST, "evil.example.net:18100"),
    ];
    let (s_admin, _, loc_admin, _) = send(
        &spoke,
        "GET",
        "/admin/work",
        None,
        &evil_headers,
        String::new(),
    )
    .await;
    assert_eq!(s_admin, StatusCode::BAD_REQUEST);
    assert!(loc_admin.is_none());

    let (s_login, _, loc_login, _) = send(
        &spoke,
        "GET",
        "/account/login",
        None,
        &evil_headers,
        String::new(),
    )
    .await;
    assert_eq!(s_login, StatusCode::BAD_REQUEST);
    assert!(loc_login.is_none());

    let (s_no_host, _, _, _) = send(
        &spoke,
        "GET",
        "/admin/work",
        None,
        &[(header::ACCEPT, "text/html")],
        String::new(),
    )
    .await;
    assert_eq!(s_no_host, StatusCode::BAD_REQUEST);

    spoke_run.shutdown().await.unwrap();
}

#[tokio::test]
async fn hub_host_only_cookie_rewrites_cross_host_next_or_falls_back_to_hub_home() {
    let store = Arc::new(MemoryAuthStore::new(256).unwrap());
    let directory = Arc::new(Directory::default());
    let shared_key = SecretString::from(b64_key(88));
    // cookie_domain 留空（host-only Cookie）。
    let hub_sso = FlySsoConfig::enabled()
        .with_cookie_name("kxed_sso")
        .with_allowed_redirect_hosts(["127.0.0.1", "192.168.22.206", "::1"])
        .with_shared_key(shared_key);

    let (mut hub_run, hub) = boot_app("hub", 1, store, directory, hub_sso).await;

    // 1. 登录提交场景：next 指向 127.0.0.1:18100，Hub 请求 Host 为 192.168.22.206:18000（在白名单内）
    //    -> 改写为同 Host 目标 http://192.168.22.206:18100/admin/work?tab=2。
    let hub_lan_host = [(header::HOST, "192.168.22.206:18000")];
    let cross_next = "/account/login?next=http%3A%2F%2F127.0.0.1%3A18100%2Fadmin%2Fwork%3Ftab%3D2";
    let (s, cookies, _, html) =
        send(&hub, "GET", cross_next, None, &hub_lan_host, String::new()).await;
    assert_eq!(s, StatusCode::OK);
    let anon = cookie_pair(&cookies, "kxed_sso").unwrap();
    let (s, cookies, loc, body) = send(
        &hub,
        "POST",
        "/account/login",
        Some(&anon),
        &hub_lan_host,
        login_form(&csrf_of(&html)),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert!(loc.is_none());
    assert!(
        body.contains(
            r#"<meta http-equiv="refresh" content="0;url=http://192.168.22.206:18100/admin/work?tab=2">"#
        ),
        "{body}"
    );
    let authed = cookie_pair(&cookies, "kxed_sso").unwrap();

    // 2. 已登录直接访问 /account/login?next=http://127.0.0.1:18100/...（复现原死循环触发点）：
    //    - Hub Host 为 192.168.22.206:18000（在白名单内）-> 改写跳同 Host。
    let (s, _, loc, _) = send(
        &hub,
        "GET",
        cross_next,
        Some(&authed),
        &hub_lan_host,
        String::new(),
    )
    .await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    assert_eq!(
        loc.as_deref(),
        Some("http://192.168.22.206:18100/admin/work?tab=2")
    );

    //    - Hub Host 为 [::1]:18000（IPv6 在白名单内）-> 改写跳同 Host IPv6。
    let (s, _, loc, _) = send(
        &hub,
        "GET",
        cross_next,
        Some(&authed),
        &[(header::HOST, "[::1]:18000")],
        String::new(),
    )
    .await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    assert_eq!(loc.as_deref(), Some("http://[::1]:18100/admin/work?tab=2"));

    // 3. 不可改写场景：Hub Host 为 10.0.0.5:18000（不在 allowed_redirect_hosts 白名单内）
    //    -> 绝不 302 回异 Host 127.0.0.1:18100，安全降级回本 Hub 默认落点 /admin/work。
    let hub_unlisted_host = [(header::HOST, "10.0.0.5:18000")];
    let (s, _, loc, _) = send(
        &hub,
        "GET",
        cross_next,
        Some(&authed),
        &hub_unlisted_host,
        String::new(),
    )
    .await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    assert_eq!(loc.as_deref(), Some("/admin/work"));

    // 未登录在 10.0.0.5:18000 提交登录后同样安全降级到 /admin/work。
    let (s, cookies, _, html) = send(
        &hub,
        "GET",
        cross_next,
        None,
        &hub_unlisted_host,
        String::new(),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let anon2 = cookie_pair(&cookies, "kxed_sso").unwrap();
    let (s, _, loc, _) = send(
        &hub,
        "POST",
        "/account/login",
        Some(&anon2),
        &hub_unlisted_host,
        login_form(&csrf_of(&html)),
    )
    .await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    assert_eq!(loc.as_deref(), Some("/admin/work"));

    hub_run.shutdown().await.unwrap();
}
