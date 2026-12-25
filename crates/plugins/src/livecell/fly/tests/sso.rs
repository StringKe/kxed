use super::service::Directory;
use crate::auth::{AuthPlugin, MemoryAuthStore};
use crate::livecell::{FlyAccountPlugin, FlyAccounts, FlySsoConfig, LivecellPlugin};
use crate::session::SessionPlugin;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode, header};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use kxed_core::SecretString;
use kxed_core::crypto::MIN_APP_KEY_BYTES;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_livecell::fly::Panel;
use kxed_livecell::{LiveComponent, RenderCtx, RenderSsr};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use std::sync::Arc;
use tower::ServiceExt;

pub(super) struct MiniWork;

impl LiveComponent for MiniWork {
    fn render(&self, _: RenderCtx<'_>) -> impl RenderSsr {
        "miniapp-workbench"
    }
}

pub(super) fn b64_key(byte: u8) -> String {
    let bytes: [u8; MIN_APP_KEY_BYTES] =
        std::array::from_fn(|i| byte.wrapping_add((i as u8).wrapping_mul(37)) ^ (i as u8));
    STANDARD.encode(bytes)
}

pub(super) async fn boot_cookie_app(
    slug: &str,
    key_byte: u8,
    store: Arc<MemoryAuthStore>,
    directory: Arc<Directory>,
    sso: FlySsoConfig,
) -> (RunningPluginHarness, Router) {
    let livecell = LivecellPlugin::new();
    let accounts = Arc::new(FlyAccounts::new("/account", "/admin/work", directory).unwrap());
    Panel::new("admin", "/admin", accounts.clone())
        .page("work", "Workbench", || MiniWork)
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

pub(super) async fn send(
    router: &Router,
    method: &str,
    uri: &str,
    cookie: Option<&str>,
    extra: &[(header::HeaderName, &str)],
    body: String,
) -> (StatusCode, Vec<String>, Option<String>, String) {
    let mut req = Request::builder().method(method).uri(uri);
    if let Some(cookie) = cookie {
        req = req.header(header::COOKIE, cookie);
    }
    for (name, value) in extra {
        req = req.header(name, *value);
    }
    if method == "POST" {
        req = req.header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
    }
    let res = router
        .clone()
        .oneshot(req.body(Body::from(body)).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let cookies = res
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok().map(str::to_owned))
        .collect();
    let location = res
        .headers()
        .get(header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let bytes = to_bytes(res.into_body(), 1024 * 1024).await.unwrap();
    (
        status,
        cookies,
        location,
        String::from_utf8_lossy(&bytes).into_owned(),
    )
}

pub(super) fn cookie_pair(cookies: &[String], name: &str) -> Option<String> {
    cookies.iter().rev().find_map(|raw| {
        let pair = raw.split(';').next()?.trim();
        pair.starts_with(&format!("{name}="))
            .then(|| pair.to_owned())
    })
}

pub(super) fn csrf_of(html: &str) -> String {
    let tag = html
        .split("<input")
        .filter_map(|part| part.split_once('>'))
        .map(|(tag, _)| tag)
        .find(|tag| tag.contains("name=\"csrf\""))
        .expect("csrf");
    tag.split("value=\"")
        .nth(1)
        .and_then(|r| r.split('"').next())
        .expect("val")
        .to_owned()
}

pub(super) fn login_form(csrf: &str) -> String {
    let encoded = utf8_percent_encode(csrf, NON_ALPHANUMERIC);
    format!("csrf={encoded}&username=alice&password=correct-password")
}

#[tokio::test]
async fn multi_app_aead_cookie_sso_roaming_and_redirect() {
    let store = Arc::new(MemoryAuthStore::new(256).unwrap());
    let directory = Arc::new(Directory::default());
    let shared_key = SecretString::from(b64_key(42));
    let hub_sso = FlySsoConfig::enabled()
        .with_cookie_name("kxed_sso")
        .with_cookie_domain(".example.com")
        .with_allowed_redirect_hosts(["miniapp.example.com"])
        .with_shared_key(shared_key.clone());
    let mini_sso = FlySsoConfig::enabled()
        .with_cookie_name("kxed_sso")
        .with_cookie_domain(".example.com")
        .with_login_url("https://hub.example.com/account/login")
        .with_allowed_redirect_hosts(["miniapp.example.com"])
        .with_shared_key(shared_key);

    let (mut hub_run, hub) =
        boot_cookie_app("hub", 1, store.clone(), directory.clone(), hub_sso).await;
    let (mut mini_run, mini) = boot_cookie_app("miniapp", 2, store, directory, mini_sso).await;

    let html_mini = [
        (header::ACCEPT, "text/html"),
        (header::HOST, "miniapp.example.com"),
    ];
    let (status, _, location, _) =
        send(&mini, "GET", "/admin/work", None, &html_mini, String::new()).await;
    assert_eq!(status, StatusCode::FOUND);
    assert_eq!(
        location.as_deref(),
        Some(
            "https://hub.example.com/account/login?next=https%3A%2F%2Fminiapp.example.com%2Fadmin%2Fwork"
        )
    );

    for bad in [
        "/account/login?next=https%3A%2F%2Fevil.com%2Fphish",
        "/account/login?next=%2F%2Fevil.com%2Fphish",
        "/account/login?next=https%3A%2F%2Fminiapp.example.com%40evil.com%2F",
    ] {
        assert_eq!(
            send(&mini, "GET", bad, None, &[], String::new()).await.0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            send(&hub, "GET", bad, None, &[], String::new()).await.0,
            StatusCode::BAD_REQUEST
        );
    }

    let login_uri = "/account/login?next=https%3A%2F%2Fminiapp.example.com%2Fadmin%2Fwork";
    let (s, cookies, _, html) = send(&hub, "GET", login_uri, None, &[], String::new()).await;
    assert_eq!(s, StatusCode::OK);
    let anon = cookie_pair(&cookies, "kxed_sso").expect("kxed_sso anon");
    let (s, cookies, loc, body) = send(
        &hub,
        "POST",
        "/account/login",
        Some(&anon),
        &[],
        login_form(&csrf_of(&html)),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert!(loc.is_none());
    assert!(
        body.contains(
            r#"<meta http-equiv="refresh" content="0;url=https://miniapp.example.com/admin/work">"#
        ),
        "{body}"
    );
    let sso_hdr = cookies
        .iter()
        .find(|r| r.starts_with("kxed_sso="))
        .expect("kxed_sso");
    assert!(
        sso_hdr.to_ascii_lowercase().contains("domain=example.com"),
        "{sso_hdr}"
    );
    let sso_cookie = cookies
        .iter()
        .rev()
        .find_map(|raw| {
            let pair = raw.split(';').next()?.trim();
            pair.starts_with("kxed_sso=").then(|| pair.to_owned())
        })
        .unwrap();

    let (s, _, _, body) = send(
        &mini,
        "GET",
        "/account/profile",
        Some(&sso_cookie),
        &[(header::ACCEPT, "text/html")],
        String::new(),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "mini profile body={body}");
    assert!(body.contains("Alice"), "mini sees the hub session identity");
    let (s, _, loc, _) = send(
        &mini,
        "GET",
        "/account/profile?return_to=%2Fadmin%2Fwork",
        None,
        &html_mini,
        String::new(),
    )
    .await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    assert_eq!(
        loc.as_deref(),
        Some(
            "https://hub.example.com/account/login?next=https%3A%2F%2Fminiapp.example.com%2Fadmin%2Fwork"
        )
    );

    mini_run.shutdown().await.unwrap();
    hub_run.shutdown().await.unwrap();
}

#[tokio::test]
async fn sso_disabled_preserves_app_slug_isolation() {
    let store = Arc::new(MemoryAuthStore::new(256).unwrap());
    let directory = Arc::new(Directory::default());
    let (mut run, router) =
        boot_cookie_app("hub", 1, store, directory, FlySsoConfig::default()).await;

    let (status, _, loc, _) = send(
        &router,
        "GET",
        "/admin/work",
        None,
        &[(header::ACCEPT, "text/html")],
        String::new(),
    )
    .await;
    assert_eq!(status, StatusCode::FOUND);
    assert_eq!(
        loc.as_deref(),
        Some("/account/login?return_to=%2Fadmin%2Fwork")
    );

    let (s, cookies, _, _) = send(&router, "GET", "/account/login", None, &[], String::new()).await;
    assert_eq!(s, StatusCode::OK);
    assert!(
        cookie_pair(&cookies, "hub_session").is_some(),
        "{cookies:?}"
    );
    let (s, cookies, _, html) =
        send(&router, "GET", "/account/login", None, &[], String::new()).await;
    let anon = cookie_pair(&cookies, "hub_session").unwrap();
    let (s2, _, _, body) = send(
        &router,
        "POST",
        "/account/login",
        Some(&anon),
        &[],
        login_form(&csrf_of(&html)),
    )
    .await;
    assert_eq!(
        (s, s2),
        (StatusCode::OK, StatusCode::SEE_OTHER),
        "{}",
        &body[body.len().saturating_sub(300)..]
    );
    run.shutdown().await.unwrap();
}

#[tokio::test]
async fn strict_origin_check_hook_toggles_runtime_login_next_validation() {
    use std::sync::atomic::{AtomicBool, Ordering};

    let strict = Arc::new(AtomicBool::new(true));
    let strict_flag = Arc::clone(&strict);

    let sso = FlySsoConfig::enabled()
        .with_cookie_name("kxed_sso")
        .with_cookie_domain(".example.com")
        .with_allowed_redirect_hosts(["spoke.example.com"])
        .with_strict_origin_check(move || strict_flag.load(Ordering::Relaxed));

    // 默认开严格校验：白名单外拒绝，白名单内放行。
    assert!(sso.is_strict_origin_check());
    assert!(
        sso.validate_next("https://spoke.example.com/admin", &["/account"])
            .is_some()
    );
    assert!(
        sso.validate_next("https://preview.example.com/admin", &["/account"])
            .is_none()
    );

    // 启动真实路由测试 /account/login?next=... 运行时热切换（无需重启）。
    let store = Arc::new(MemoryAuthStore::new(64).unwrap());
    let directory = Arc::new(Directory::default());
    let (mut run, router) = boot_cookie_app("hub", 1, store, directory, sso.clone()).await;

    // 1. 严格模式开启 -> 非白名单 origin 返回 400 BAD_REQUEST。
    let (s_strict, _, _, _) = send(
        &router,
        "GET",
        "/account/login?next=https%3A%2F%2Fpreview.example.com%2Fadmin",
        None,
        &[],
        String::new(),
    )
    .await;
    assert_eq!(s_strict, StatusCode::BAD_REQUEST);

    // 2. 运行时动态关闭严格校验（模拟 Feature Flag 切换）-> 同一实例立即放行合法 https 地址，且完成登录后跳回目标地址。
    strict.store(false, Ordering::Relaxed);
    assert!(!sso.is_strict_origin_check());
    let (s_relaxed, cookies, _, html) = send(
        &router,
        "GET",
        "/account/login?next=https%3A%2F%2Fpreview.example.com%2Fadmin",
        None,
        &[],
        String::new(),
    )
    .await;
    assert_eq!(s_relaxed, StatusCode::OK);

    // 宽松模式仍拒绝非法协议、userinfo、路径穿越与排除的账户路由。
    assert!(
        sso.validate_next("javascript:alert(1)", &["/account"])
            .is_none()
    );
    assert!(
        sso.validate_next("//evil.example.com/admin", &["/account"])
            .is_none()
    );
    assert!(
        sso.validate_next("https://user:pass@preview.example.com/admin", &["/account"])
            .is_none()
    );
    assert!(
        sso.validate_next("https://preview.example.com/../secret", &["/account"])
            .is_none()
    );
    assert!(sso.validate_next("/account/login", &["/account"]).is_none());

    // 登录后跳转应回到动态放行的目标地址（跨源使用 200 meta-refresh 页兼容严格 CSP）。
    let anon = cookie_pair(&cookies, "kxed_sso").unwrap();
    let (s_post, _, loc, body) = send(
        &router,
        "POST",
        "/account/login",
        Some(&anon),
        &[],
        login_form(&csrf_of(&html)),
    )
    .await;
    assert_eq!(s_post, StatusCode::OK);
    assert!(loc.is_none());
    assert!(
        body.contains(
            r#"<meta http-equiv="refresh" content="0;url=https://preview.example.com/admin">"#
        ),
        "{body}"
    );

    // 3. 运行时切回严格模式 -> 立即重新拒绝非白名单 origin。
    strict.store(true, Ordering::Relaxed);
    let (s_restored, _, _, _) = send(
        &router,
        "GET",
        "/account/login?next=https%3A%2F%2Fpreview.example.com%2Fadmin",
        None,
        &[],
        String::new(),
    )
    .await;
    assert_eq!(s_restored, StatusCode::BAD_REQUEST);

    run.shutdown().await.unwrap();
}
