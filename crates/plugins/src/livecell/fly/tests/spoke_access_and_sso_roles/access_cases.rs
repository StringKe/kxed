use super::{
    ErroringAuthorizer, EvalErrorDecisionAuthorizer, SPOKE_BIZ_POLICY, biz_router, seal_sso_cookie,
    spoke_biz_schema, test_spoke_sso,
};
use crate::livecell::fly::sso_stateless::{StatelessSsoClaims, now_unix};
use crate::livecell::fly::tests::sso::{b64_key, send};
use crate::livecell::{FlyAccountPlugin, FlyAccounts, Tenancy, fly_access_schema_fragment};
use kxed_core::auth::Authorizer;
use kxed_core::http::StatusCode;
use kxed_core::testing::PluginHarness;
use kxed_livecell::fly::{AppLink, PanelAccess};
use std::sync::Arc;

#[tokio::test]
async fn spoke_panel_access_is_fail_closed_without_matching_permit_policy() {
    let sso = test_spoke_sso(51);
    let fly = FlyAccountPlugin::stateless_spoke("/account", "/admin/work")
        .unwrap()
        .with_tenancy(Tenancy::Single)
        .with_sso(sso.clone());

    let mut running = PluginHarness::new()
        .config_override("app.slug", "spoke_deny")
        .config_override("app.key", b64_key(52).as_str())
        .config_override("session.cookie.secure", false)
        .plugin(fly)
        .boot_http(biz_router(), None)
        .await
        .unwrap();

    let router = running.http().unwrap();
    let cookie = seal_sso_cookie(&sso, "42", "default", &["admin"]);
    // 触发一次 HTTP 请求让 StatelessSsoRuntime 验签并缓存 claims。
    let _ = send(
        &router,
        "GET",
        "/api/view",
        Some(&cookie),
        &[],
        String::new(),
    )
    .await;

    let accounts = running.state::<FlyAccounts>().unwrap();
    let viewer = StatelessSsoClaims::new("42", now_unix().unwrap(), now_unix().unwrap() + 3600)
        .with_tenant("default")
        .with_roles(["admin"])
        .to_viewer("user");

    // 无任何 permit 策略时，必须 fail-closed 拒绝（绝对不能返回 Ok(true)）。
    let allowed = accounts
        .allows("admin", &viewer, "/admin/work")
        .await
        .unwrap();
    assert!(
        !allowed,
        "spoke panel access without permit policy must deny"
    );

    let batch = accounts
        .allows_paths(
            "admin",
            &viewer,
            &["/admin/work".into(), "/admin/secret".into()],
        )
        .await
        .unwrap();
    assert_eq!(batch, vec![false, false]);

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn spoke_panel_access_and_accessible_apps_are_fail_closed_on_authorizer_errors() {
    for (slug, authorizer) in [
        (
            "err_authz",
            Arc::new(ErroringAuthorizer) as Arc<dyn Authorizer>,
        ),
        (
            "eval_err_authz",
            Arc::new(EvalErrorDecisionAuthorizer) as Arc<dyn Authorizer>,
        ),
    ] {
        let sso = test_spoke_sso(53);
        let fly = FlyAccountPlugin::stateless_spoke("/account", "/admin/work")
            .unwrap()
            .with_tenancy(Tenancy::Single)
            .with_sso(sso.clone())
            .with_authorizer(authorizer)
            .with_accessible_apps([
                AppLink::new("Hub", "https://hub.example.com/admin").slug("hub")
            ]);

        let mut running = PluginHarness::new()
            .config_override("app.slug", slug)
            .config_override("app.key", b64_key(54).as_str())
            .config_override("session.cookie.secure", false)
            .plugin(fly)
            .boot_http(biz_router(), None)
            .await
            .unwrap();

        let router = running.http().unwrap();
        let cookie = seal_sso_cookie(&sso, "7", "default", &["admin"]);
        let _ = send(
            &router,
            "GET",
            "/api/view",
            Some(&cookie),
            &[],
            String::new(),
        )
        .await;

        let accounts = running.state::<FlyAccounts>().unwrap();
        let viewer = StatelessSsoClaims::new("7", now_unix().unwrap(), now_unix().unwrap() + 3600)
            .with_tenant("default")
            .with_roles(["admin"])
            .to_viewer("user");

        assert!(
            !accounts
                .allows("admin", &viewer, "/admin/work")
                .await
                .unwrap(),
            "{slug}: authorizer error must fail-closed"
        );
        assert!(
            accounts.accessible_apps(&viewer).await.is_empty(),
            "{slug}: accessible_apps must fail-closed on authorizer error"
        );

        running.shutdown().await.unwrap();
    }
}

#[tokio::test]
async fn spoke_panel_access_allow_deny_and_accessible_apps_filter_via_cedar() {
    let sso = test_spoke_sso(61);
    let fly = FlyAccountPlugin::stateless_spoke("/account", "/admin/work")
        .unwrap()
        .with_tenancy(Tenancy::Single)
        .with_sso(sso.clone())
        .with_schema_fragment(spoke_biz_schema())
        .with_schema_fragment(fly_access_schema_fragment())
        .with_policies(SPOKE_BIZ_POLICY)
        .with_accessible_apps([
            AppLink::new("Hub", "https://hub.example.com/admin").slug("hub"),
            AppLink::new("Orders", "{scheme}://{host}/orders")
                .slug("orders")
                .description("Order console"),
            AppLink::new("Billing", "https://billing.example.com/admin").slug("billing"),
            AppLink::new("Evil", "javascript:alert(1)").slug("evil"),
        ]);

    let mut running = PluginHarness::new()
        .config_override("app.slug", "hub")
        .config_override("app.key", b64_key(62).as_str())
        .config_override("session.cookie.secure", false)
        .plugin(fly)
        .boot_http(biz_router(), None)
        .await
        .unwrap();

    let router = running.http().unwrap();
    let accounts = running.state::<FlyAccounts>().unwrap();

    // 1. viewer 角色：通过无状态 SSO Cookie 验签写入 EntityStore。
    let viewer_cookie = seal_sso_cookie(&sso, "101", "default", &["viewer"]);
    let (s, _, _, _) = send(
        &router,
        "GET",
        "/api/view",
        Some(&viewer_cookie),
        &[],
        String::new(),
    )
    .await;
    assert_eq!(s, StatusCode::OK);

    let viewer = StatelessSsoClaims::new("101", now_unix().unwrap(), now_unix().unwrap() + 3600)
        .with_tenant("default")
        .with_roles(["viewer"])
        .to_viewer("user")
        .with_request_scheme("https")
        .with_request_host("console.example.com");

    // 放行路径：/admin/work Allow；拒绝路径：/admin/secret Deny。
    assert!(
        accounts
            .allows("admin", &viewer, "/admin/work")
            .await
            .unwrap()
    );
    assert!(
        !accounts
            .allows("admin", &viewer, "/admin/secret")
            .await
            .unwrap()
    );
    let paths_result = accounts
        .allows_paths(
            "admin",
            &viewer,
            &["/admin/work".into(), "/admin/secret".into()],
        )
        .await
        .unwrap();
    assert_eq!(paths_result, vec![true, false]);

    // mesh_accessible_apps：仅保留 Cedar 放行且 URL 安全的应用，并标记当前应用 hub 为 active。
    let apps = accounts.accessible_apps(&viewer).await;
    let slugs: Vec<Option<&str>> = apps.iter().map(AppLink::slug_text).collect();
    assert_eq!(slugs, vec![Some("hub"), Some("orders")]);
    assert!(apps[0].is_active(), "current app.slug `hub` must be active");
    assert!(!apps[1].is_active());
    assert_eq!(apps[1].url(), "https://console.example.com/orders");
    assert_eq!(apps[1].description_text(), Some("Order console"));

    // 2. admin 角色：对任意路径均放行。
    let admin_cookie = seal_sso_cookie(&sso, "202", "default", &["admin"]);
    let (s, _, _, _) = send(
        &router,
        "GET",
        "/api/manage",
        Some(&admin_cookie),
        &[],
        String::new(),
    )
    .await;
    assert_eq!(s, StatusCode::OK);

    let admin_viewer =
        StatelessSsoClaims::new("202", now_unix().unwrap(), now_unix().unwrap() + 3600)
            .with_tenant("default")
            .with_roles(["admin"])
            .to_viewer("user");
    assert!(
        accounts
            .allows("admin", &admin_viewer, "/admin/secret")
            .await
            .unwrap()
    );

    // 3. 无角色用户：面板与跨应用列表均拒绝/为空。
    let guest_cookie = seal_sso_cookie(&sso, "303", "default", &[]);
    let (s, _, _, _) = send(
        &router,
        "GET",
        "/api/view",
        Some(&guest_cookie),
        &[],
        String::new(),
    )
    .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let guest_viewer =
        StatelessSsoClaims::new("303", now_unix().unwrap(), now_unix().unwrap() + 3600)
            .with_tenant("default")
            .to_viewer("user");
    assert!(
        !accounts
            .allows("admin", &guest_viewer, "/admin/work")
            .await
            .unwrap()
    );
    assert!(accounts.accessible_apps(&guest_viewer).await.is_empty());

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn spoke_account_tokens_route_and_menu_forward_to_hub() {
    let mut sso = test_spoke_sso(71);
    sso.login_url = Some("{scheme}://{host}/account/login".to_owned());
    sso.allowed_redirect_hosts = vec!["spoke.example.com".to_owned()];

    let fly = FlyAccountPlugin::stateless_spoke("/account", "/admin/work")
        .unwrap()
        .with_tenancy(Tenancy::Single)
        .with_sso(sso);

    let mut running = PluginHarness::new()
        .config_override("app.slug", "spoke_tokens")
        .config_override("app.key", b64_key(72).as_str())
        .config_override("session.cookie.secure", false)
        .plugin(fly)
        .boot_http(biz_router(), None)
        .await
        .unwrap();

    let accounts = running.state::<FlyAccounts>().unwrap();
    assert_eq!(
        accounts.account_tokens_url().as_deref(),
        Some("/account/tokens")
    );

    let router = running.http().unwrap();
    let headers = [(kxed_core::http::header::HOST, "spoke.example.com")];
    for action in ["profile", "sessions", "tokens"] {
        let path = format!("/account/{action}?return_to=%2Fadmin%2Fwork");
        let (status, _, loc, _) = send(&router, "GET", &path, None, &headers, String::new()).await;
        assert_eq!(status, StatusCode::SEE_OTHER, "path={path}");
        assert_eq!(
            loc.as_deref(),
            Some(
                format!(
                    "http://spoke.example.com/account/{action}?return_to=http%3A%2F%2Fspoke.example.com%2Fadmin%2Fwork"
                )
                .as_str()
            ),
            "path={path}"
        );
    }

    let (status, _, loc, _) = send(
        &router,
        "GET",
        "/account/tokens",
        None,
        &headers,
        String::new(),
    )
    .await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert_eq!(
        loc.as_deref(),
        Some("http://spoke.example.com/account/tokens")
    );

    running.shutdown().await.unwrap();
}
