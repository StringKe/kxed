use super::service::Directory;
use super::sso::b64_key;
#[cfg(feature = "mesh-iam")]
use super::sso::{cookie_pair, csrf_of, send};
use crate::auth::{AuthPlugin, MemoryAuthStore};
use crate::livecell::{FlyAccountPlugin, FlyAccounts, FlySsoConfig, LivecellPlugin};
use crate::session::SessionPlugin;
#[cfg(feature = "mesh-iam")]
use axum::http::{header, StatusCode};
use axum::Router;
use kxed_core::testing::PluginHarness;
#[cfg(feature = "mesh-iam")]
use kxed_livecell::fly::Panel;
#[cfg(feature = "mesh-iam")]
use kxed_livecell::{Html, LiveComponent, RenderCtx};
#[cfg(feature = "mesh-iam")]
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use std::sync::Arc;

#[cfg(feature = "mesh-iam")]
struct LocalWorkPage;

#[cfg(feature = "mesh-iam")]
impl LiveComponent for LocalWorkPage {
    fn render(&self, _: RenderCtx<'_>) -> Html {
        Html::text("local-multihost-workbench")
    }
}

#[cfg(feature = "mesh-iam")]
fn login_form(csrf: &str) -> String {
    let encoded = utf8_percent_encode(csrf, NON_ALPHANUMERIC);
    format!("csrf={encoded}&username=alice&password=correct-password")
}

#[test]
fn allowed_redirect_hosts_supports_private_and_cidr_and_enforces_local_env_gate() {
    let private_sso = FlySsoConfig::enabled()
        .with_login_url("http://{host}:18000/account/login")
        .with_allowed_redirect_hosts(["private"]);

    // local 环境放行，非 local 环境硬拦截。
    assert!(private_sso.validate_for_environment("local").is_ok());
    for env in ["production", "staging"] {
        let err = private_sso
            .validate_for_environment(env)
            .unwrap_err()
            .to_string();
        assert!(err.contains("KXED_ENV=local"), "env={env} err={err}");
    }

    // "private" 覆盖 localhost、127.0.0.0/8、::1、RFC 1918 与 Tailscale CGNAT 100.64.0.0/10。
    for ok_url in [
        "http://localhost:18100/admin",
        "http://127.0.0.1:18100/admin",
        "http://127.10.20.30:18100/admin",
        "http://[::1]:18100/admin",
        "http://10.0.0.8:18100/admin",
        "http://172.16.5.9:18100/admin",
        "http://172.31.255.1:18100/admin",
        "http://192.168.22.206:18100/admin",
        "http://100.64.0.1:18100/admin",
        "http://100.127.255.254:18100/admin",
    ] {
        assert!(
            private_sso.validate_next(ok_url, &["/account"]).is_some(),
            "expected private match: {ok_url}"
        );
    }
    for denied_url in [
        "http://8.8.8.8:18100/admin",
        "http://100.63.255.255:18100/admin",
        "http://100.128.0.1:18100/admin",
        "http://172.15.0.1:18100/admin",
        "http://172.32.0.1:18100/admin",
        "https://evil.example.com/admin",
    ] {
        assert!(
            private_sso
                .validate_next(denied_url, &["/account"])
                .is_none(),
            "expected private reject: {denied_url}"
        );
    }

    // 显式 CIDR 匹配与非 local 环境硬拦截。
    let cidr_sso = FlySsoConfig::enabled().with_allowed_redirect_hosts([
        "192.168.0.0/16",
        "100.64.0.0/10",
        "fc00::/7",
    ]);
    assert!(cidr_sso.validate_for_environment("local").is_ok());
    assert!(cidr_sso.validate_for_environment("production").is_err());
    assert!(cidr_sso
        .validate_next("http://192.168.99.5:18100/admin", &["/account"])
        .is_some());
    assert!(cidr_sso
        .validate_next("http://100.90.1.2:18100/admin", &["/account"])
        .is_some());
    assert!(cidr_sso
        .validate_next("http://[fd12::1]:18100/admin", &["/account"])
        .is_some());
    assert!(cidr_sso
        .validate_next("http://192.169.0.1:18100/admin", &["/account"])
        .is_none());
    assert!(cidr_sso
        .validate_next("http://10.0.0.1:18100/admin", &["/account"])
        .is_none());

    // CSP form-action 自动跳过 private 与 CIDR，不输出非法指令。
    assert!(private_sso.form_action_origins().is_empty());
    assert!(cidr_sso.form_action_origins().is_empty());
}

#[tokio::test]
async fn non_local_environment_rejects_private_or_cidr_allowed_hosts_at_startup() {
    let store = Arc::new(MemoryAuthStore::new(64).unwrap());
    let directory = Arc::new(Directory::default());
    let accounts = Arc::new(FlyAccounts::new("/account", "/admin/work", directory).unwrap());
    let sso = FlySsoConfig::enabled().with_allowed_redirect_hosts(["private"]);
    let app_key = b64_key(91);

    let err = PluginHarness::new()
        .environment("production")
        .config_override("app.slug", "hub")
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
        .plugin(LivecellPlugin::new())
        .boot_http(Router::new(), None)
        .await
        .err()
        .expect("production must reject private allowed_redirect_hosts")
        .to_string();
    assert!(err.contains("KXED_ENV=local"), "{err}");
}

#[cfg(feature = "mesh-iam")]
#[tokio::test]
async fn mesh_iam_admin_url_placeholder_expands_per_request_host_in_panel_switcher() {
    use crate::mesh::iam::{AppManifest, IamRole, MemoryIamStore, MeshIamHub};
    use crate::mesh::MeshPlugin;
    use kxed_livecell::fly::panel::PanelAccess;
    use kxed_livecell::Viewer;

    // 校验 MeshIamConfig 对 {host} / {scheme} 占位符的静态验证。
    let valid_cfg: crate::mesh::MeshIamConfig =
        serde_json::from_value(serde_json::json!({ "admin_url": "http://{host}:18100/admin" }))
            .unwrap();
    assert!(valid_cfg.validate().is_ok());
    let valid_scheme_cfg: crate::mesh::MeshIamConfig =
        serde_json::from_value(serde_json::json!({ "admin_url": "{scheme}://{host}:18100/admin" }))
            .unwrap();
    assert!(valid_scheme_cfg.validate().is_ok());
    let bad_cfg: crate::mesh::MeshIamConfig =
        serde_json::from_value(serde_json::json!({ "admin_url": "http://{host}.evil.com/admin" }))
            .unwrap();
    assert!(bad_cfg.validate().is_err());

    let iam_store = Arc::new(MemoryIamStore::new());
    let hub = MeshIamHub::new(iam_store);
    hub.register_app_local(AppManifest::new("hub", "Hub", "http://{host}:18000/admin"))
        .await
        .unwrap();
    hub.register_app_local(AppManifest::new(
        "billing",
        "Billing",
        "{scheme}://{host}:18100/admin",
    ))
    .await
    .unwrap();
    let admin_role = hub
        .upsert_role(None, IamRole::new("admin", "Admin").with_super_admin(true))
        .await
        .unwrap();
    hub.assign_role(None, "alice", &admin_role.id)
        .await
        .unwrap();
    hub.assign_role_in_tenant(None, "alice", "alpha", &admin_role.id)
        .await
        .unwrap();

    let store = Arc::new(MemoryAuthStore::new(64).unwrap());
    let directory = Arc::new(Directory::default());
    let accounts = Arc::new(FlyAccounts::new("/account", "/admin/work", directory).unwrap());
    let livecell = LivecellPlugin::new();
    Panel::new("admin", "/admin", accounts.clone())
        .page("work", "Workbench", || LocalWorkPage)
        .register(&livecell.runtime())
        .unwrap();
    let app_key = b64_key(95);
    let mut running = PluginHarness::new()
        .config_override("app.slug", "hub")
        .config_override("app.key", app_key.as_str())
        .config_override("audit.actor_id_type", "varchar")
        .config_override("session.backend", "cookie")
        .config_override("session.cookie.secure", false)
        .plugin(MeshPlugin::new().with_iam_hub(hub))
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(store, accounts.clone())
                .with_sessions(),
        )
        .plugin(FlyAccountPlugin::new(accounts.clone()))
        .plugin(livecell)
        .boot_http(Router::new(), None)
        .await
        .unwrap();

    for (host, scheme, exp_hub, exp_billing) in [
        (
            "127.0.0.1",
            "http",
            "http://127.0.0.1:18000/admin",
            "http://127.0.0.1:18100/admin",
        ),
        (
            "192.168.22.206",
            "http",
            "http://192.168.22.206:18000/admin",
            "http://192.168.22.206:18100/admin",
        ),
        (
            "100.88.1.2",
            "https",
            "http://100.88.1.2:18000/admin",
            "https://100.88.1.2:18100/admin",
        ),
        (
            "::1",
            "http",
            "http://[::1]:18000/admin",
            "http://[::1]:18100/admin",
        ),
    ] {
        let viewer = Viewer::authenticated("alice")
            .with_tenant("default")
            .with_request_host(host)
            .with_request_scheme(scheme);
        let links = accounts.accessible_apps(&viewer).await;
        let urls: Vec<(&str, &str)> = links
            .iter()
            .map(|l| (l.slug_text().unwrap_or(""), l.url()))
            .collect();
        assert!(
            urls.contains(&("hub", exp_hub)),
            "host={host} urls={urls:?}"
        );
        assert!(
            urls.contains(&("billing", exp_billing)),
            "host={host} urls={urls:?}"
        );
    }

    // 缺少 request_host 时绝不泄漏未展开的 {host} 占位符链接。
    let no_host_viewer = Viewer::authenticated("alice").with_tenant("default");
    assert!(accounts.accessible_apps(&no_host_viewer).await.is_empty());

    // 真实 HTTP 渲染 Fly 面板：验证侧栏 HTML 中按当前请求 Host 动态展开 admin_url。
    let router = running.http().unwrap();
    let (s, cookies, _, html) =
        send(&router, "GET", "/account/login", None, &[], String::new()).await;
    assert_eq!(s, StatusCode::OK);
    let anon = cookie_pair(&cookies, "hub_session").unwrap();
    let (s, cookies, _, _) = send(
        &router,
        "POST",
        "/account/login",
        Some(&anon),
        &[],
        login_form(&csrf_of(&html)),
    )
    .await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    let authed = cookie_pair(&cookies, "hub_session").unwrap();

    for (req_host, expected_href) in [
        ("127.0.0.1:18000", "http://127.0.0.1:18100/admin"),
        ("192.168.22.206:18000", "http://192.168.22.206:18100/admin"),
    ] {
        let (s, _, _, page_html) = send(
            &router,
            "GET",
            "/admin/work",
            Some(&authed),
            &[(header::ACCEPT, "text/html"), (header::HOST, req_host)],
            String::new(),
        )
        .await;
        assert_eq!(s, StatusCode::OK, "host={req_host}");
        assert!(
            page_html.contains(expected_href),
            "host={req_host} expected {expected_href} in panel HTML"
        );
        assert!(
            !page_html.contains("{host}"),
            "host={req_host} must not leak raw {{host}} placeholder"
        );
    }

    running.shutdown().await.unwrap();
}
