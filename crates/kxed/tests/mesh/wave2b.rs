#![cfg(all(feature = "mesh-iam", feature = "livecell-fly"))]

use super::support::{app_config, mesh_config, mesh_url, wait_for_peers, PSK_PRIMARY};
use kxed::config::ConfigLoader;
use kxed::plugins::livecell::fly::account::AccountLifecycleEvent;
use kxed::plugins::livecell::fly::PanelAccess;
use kxed::plugins::livecell::{
    FlyAccountPlugin, FlyAccounts, FlySsoConfig, LivecellPlugin, StatelessSsoClaims,
};
use kxed::plugins::mesh::iam::{
    AppCtxMeshIam, AppManifest, IamRole, MeshIamHub, MeshIamSpoke, PermissionSpec,
};
use kxed::plugins::mesh::{AppCtxMesh, MeshPlugin};
use kxed::prelude::*;
use kxed_core::crypto::{AppKey, Crypto};
use kxed_core::testing::{PluginHarness, EVENT_LIMIT};
use kxed_core::SecretString;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const APP_KEY_B64: &str =
    "ASdJc5G/2QMhR3mTse8JI0FnidPxHzlDYYfZ8xEvSWOB58kzEX9Zg+HHORNxr4njwScJU7Gf+cMhB1mzke/JIw==";
const SSO_KEY_B64: &str = APP_KEY_B64;

fn sso_spoke_config() -> FlySsoConfig {
    FlySsoConfig::enabled()
        .with_stateless(true)
        .with_shared_key(SecretString::from(SSO_KEY_B64))
        .with_login_url("https://hub.example.com/account/login")
}

fn seal_sso_cookie(cookie_name: &str, claims: &StatelessSsoClaims) -> String {
    let key = AppKey::from_base64(SSO_KEY_B64).expect("valid sso key");
    let crypto = Crypto::new(key);
    let purpose = format!("kxed fly stateless sso v1:{cookie_name}");
    let token = crypto
        .encrypt(&purpose, &serde_json::to_vec(claims).unwrap())
        .expect("encrypt claims");
    format!("{cookie_name}={token}")
}

#[test]
fn p0_2_stateless_spoke_config_check_requires_no_database_and_zero_process_local() {
    let loader = app_config("billing", None)
        .with_override("app.key", APP_KEY_B64)
        .unwrap()
        .with_override("fabric.seeds", vec!["127.0.0.1:7001"])
        .unwrap()
        .with_override("fabric.placement.expected_nodes", 2)
        .unwrap();
    let report = App::new()
        .without_logging()
        .config(loader)
        .plugin(LivecellPlugin::new())
        .plugin(
            FlyAccountPlugin::stateless_spoke("/account", "/admin")
                .expect("valid paths")
                .with_sso(sso_spoke_config()),
        )
        .check_config();
    assert!(
        report.is_ok(),
        "stateless spoke must pass config check with N=2 and no SeaOrmPlugin: {:?}",
        report.errors
    );
}

#[test]
fn p0_2_stateless_spoke_rejects_missing_sso_invariants() {
    let loader = ConfigLoader::testing()
        .with_override("app.slug", "billing")
        .unwrap()
        .with_override("app.key", APP_KEY_B64)
        .unwrap();
    let report = App::new()
        .without_logging()
        .config(loader)
        .plugin(LivecellPlugin::new())
        .plugin(FlyAccountPlugin::stateless_spoke("/account", "/admin").expect("valid paths"))
        .check_config();
    assert!(!report.is_ok(), "missing sso config must fail check_config");
}

#[tokio::test]
async fn wave2b_stateless_spoke_dynamic_apps_and_lifecycle_broadcast_e2e() {
    let hub_iam = MeshIamHub::in_memory();
    hub_iam
        .register_app_local(
            AppManifest::new("hub", "Hub Console", "https://hub.example.com/admin")
                .with_description("Central Hub"),
        )
        .await
        .unwrap();
    hub_iam
        .register_app_local(
            AppManifest::new("evil", "Evil App", "javascript:alert(1)")
                .with_description("Unsafe URL must be filtered"),
        )
        .await
        .unwrap();

    // 1. 启动无数据库 Spoke（真实 HTTP 服务，[mesh.iam].admin_url 覆盖清单地址，TTL 60s 验证推送即时失效）
    let mut spoke_cfg = mesh_config(PSK_PRIMARY, &[], &[], "billing-1", Vec::new());
    spoke_cfg.iam.admin_url = Some("https://billing.example.com/admin".to_owned());
    let spoke_manifest = AppManifest::new("billing", "Billing", "http://127.0.0.1:18999/admin")
        .with_description("Billing Console")
        .with_role("editor");
    let spoke_iam =
        MeshIamSpoke::new("hub", spoke_manifest).with_cache_ttl(Duration::from_secs(60));
    let spoke_loader = app_config("billing", None)
        .with_override("app.key", APP_KEY_B64)
        .unwrap();
    let spoke = App::new()
        .without_logging()
        .config(spoke_loader)
        .plugin(LivecellPlugin::new())
        .plugin(
            MeshPlugin::new()
                .with_config(spoke_cfg)
                .with_iam_spoke(spoke_iam),
        )
        .plugin(
            FlyAccountPlugin::stateless_spoke("/account", "/admin")
                .unwrap()
                .with_sso(sso_spoke_config()),
        )
        .start()
        .await
        .expect("start spoke");
    let spoke_addr = spoke.http_addr();

    // 2. 启动 Hub（PluginHarness 主动拨号 Spoke，验证双向对等 Mesh + MeshIamHub + FlyAccounts 联动）
    let hub_cfg = mesh_config(
        PSK_PRIMARY,
        &[],
        &[],
        "hub-1",
        vec![("billing", vec![mesh_url(spoke_addr)])],
    );
    let mut hub = PluginHarness::new()
        .config_override("app.slug", "hub")
        .config_override("app.key", APP_KEY_B64)
        .plugin(LivecellPlugin::new())
        .plugin(
            MeshPlugin::new()
                .with_config(hub_cfg)
                .with_iam_hub(hub_iam.clone()),
        )
        .plugin(
            FlyAccountPlugin::stateless_spoke("/account", "/admin")
                .unwrap()
                .with_sso(sso_spoke_config()),
        )
        .boot()
        .await
        .expect("boot hub");

    let hub_ctx = AppCtx::new(hub.app_state());
    let spoke_ctx = spoke.app().clone();
    wait_for_peers(&hub_ctx, "billing", 1).await;
    wait_for_peers(&spoke_ctx, "hub", 1).await;

    let effective_spoke = spoke_ctx.iam_spoke().expect("spoke handle");
    assert_eq!(
        effective_spoke.manifest().admin_url,
        "https://billing.example.com/admin"
    );
    let deadline = tokio::time::Instant::now() + EVENT_LIMIT;
    loop {
        let apps = hub_iam.registered_apps().await.unwrap();
        if apps
            .iter()
            .any(|a| a.app_slug == "billing" && a.admin_url == "https://billing.example.com/admin")
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "spoke manifest with overridden admin_url did not register on hub"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }

    let editor_role = hub_iam
        .upsert_role(
            Some(&hub_ctx.mesh()),
            IamRole::new("editor", "Editor").with_permission("billing:*"),
        )
        .await
        .unwrap();
    let evil_role = hub_iam
        .upsert_role(
            Some(&hub_ctx.mesh()),
            IamRole::new("evil_viewer", "Evil Viewer").with_permission("evil:*"),
        )
        .await
        .unwrap();
    let admin_role = hub_iam
        .upsert_role(
            Some(&hub_ctx.mesh()),
            IamRole::new("admin", "Admin").with_permission("billing:*"),
        )
        .await
        .unwrap();
    hub_iam
        .set_user_roles_in_tenant(
            Some(&hub_ctx.mesh()),
            "42",
            "t1",
            &[editor_role.id.clone(), evil_role.id.clone()],
        )
        .await
        .unwrap();

    // 通过 Spoke 真实 HTTP 端口验签合法 AEAD Cookie，写入 StatelessSsoRuntime 缓存
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let claims = StatelessSsoClaims::new("42", now - 5, now + 300)
        .with_tenant("t1")
        .with_roles(["member"]);
    let cookie = seal_sso_cookie("kxed_sso", &claims);
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let _ = client
        .get(format!("http://{spoke_addr}/admin"))
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap();

    let spoke_accounts = spoke_ctx.state::<FlyAccounts>().expect("spoke FlyAccounts");
    let guard_name = spoke_ctx
        .state::<kxed::plugins::auth::AuthGuards>()
        .expect("AuthGuards")
        .default_guard()
        .as_str()
        .to_owned();
    let viewer = claims.to_viewer(&guard_name);
    assert!(
        spoke_accounts
            .allows("admin", &viewer, "/admin")
            .await
            .unwrap(),
        "authorized user must pass PanelAccess::allows"
    );

    // P1-2: 动态侧栏仅含已授权且 URL 安全的应用，且当前应用为 active
    let links = spoke_accounts.accessible_apps(&viewer).await;
    assert_eq!(
        links.len(),
        1,
        "unsafe javascript: URL must be filtered out"
    );
    assert_eq!(links[0].name(), "Billing");
    assert_eq!(links[0].url(), "https://billing.example.com/admin");
    assert!(links[0].is_active());

    // P0-4: 预热 Spoke 缓存后，在 Hub 改角色并派发 MemberRoleChanged，验证广播驱逐缓存且不删绑定
    let before = effective_spoke
        .resolve_in_tenant(&spoke_ctx.mesh(), "42", "t1")
        .await
        .unwrap();
    assert!(before.has_role("editor"));
    hub_iam
        .store()
        .set_user_roles("42", "t1", std::slice::from_ref(&admin_role.id))
        .await
        .unwrap();
    let hub_accounts = hub_ctx.state::<FlyAccounts>().expect("hub FlyAccounts");
    hub_accounts
        .emit_lifecycle(AccountLifecycleEvent::MemberRoleChanged {
            user_id: 42,
            tenant_id: "t1".to_owned(),
            role: "admin".to_owned(),
        })
        .await;
    let deadline = tokio::time::Instant::now() + EVENT_LIMIT;
    loop {
        let resolved = effective_spoke
            .resolve_in_tenant(&spoke_ctx.mesh(), "42", "t1")
            .await
            .unwrap();
        if resolved.has_role("admin") {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "MemberRoleChanged did not invalidate spoke cache promptly"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    assert!(
        !hub_iam
            .list_user_roles_in_tenant("42", "t1")
            .await
            .unwrap()
            .is_empty(),
        "MemberRoleChanged must NOT delete hub role bindings"
    );

    // P0-4: 停用账号触发 revoke_user_all，绑定清空且 Spoke 即时拒绝
    hub_accounts
        .emit_lifecycle(AccountLifecycleEvent::UserDisabled { user_id: 42 })
        .await;
    assert!(hub_iam
        .list_user_roles_in_tenant("42", "t1")
        .await
        .unwrap()
        .is_empty());
    let deadline = tokio::time::Instant::now() + EVENT_LIMIT;
    loop {
        if !spoke_accounts
            .allows("admin", &viewer, "/admin")
            .await
            .unwrap()
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "UserDisabled did not revoke spoke access promptly"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }

    spoke.shutdown().await.unwrap();
    hub.shutdown().await.unwrap();
}

#[tokio::test]
async fn stateless_spoke_http_handler_receives_grants_from_claims_and_mesh_iam() {
    let hub_iam = MeshIamHub::in_memory();
    let editor_role = hub_iam
        .upsert_role(
            None,
            IamRole::new("editor", "Billing Editor").with_permission("billing:*"),
        )
        .await
        .unwrap();
    hub_iam
        .assign_role_in_tenant(None, "42", "t1", &editor_role.id)
        .await
        .unwrap();

    let mut spoke_cfg = mesh_config(PSK_PRIMARY, &[], &[], "billing-http-1", Vec::new());
    spoke_cfg.iam.admin_url = Some("https://billing.example.com/admin".to_owned());
    let spoke_manifest = AppManifest::new("billing", "Billing", "http://127.0.0.1:18999/admin")
        .with_permission(PermissionSpec::new("billing:invoice:read", "Read Invoice"))
        .with_permission(PermissionSpec::new(
            "billing:invoice:write",
            "Write Invoice",
        ));
    let spoke_iam =
        MeshIamSpoke::new("hub", spoke_manifest).with_cache_ttl(Duration::from_secs(60));
    let spoke_loader = app_config("billing", None)
        .with_override("app.key", APP_KEY_B64)
        .unwrap();

    let spoke = App::new()
        .without_logging()
        .config(spoke_loader)
        .plugin(LivecellPlugin::new())
        .plugin(
            MeshPlugin::new()
                .with_config(spoke_cfg)
                .with_iam_spoke(spoke_iam),
        )
        .plugin(
            FlyAccountPlugin::stateless_spoke("/account", "/admin")
                .unwrap()
                .with_sso(sso_spoke_config()),
        )
        .routes(|router| {
            router.route(
                "/api/whoami",
                get(|ctx: AppCtx| async move {
                    let grants = ctx.grants().await?;
                    let roles: Vec<&str> = grants.roles().collect();
                    let permissions: Vec<&str> = grants.permissions().collect();
                    Ok::<_, AppErr>(axum::Json(serde_json::json!({
                        "roles": roles,
                        "permissions": permissions,
                    })))
                }),
            );
            router.route(
                "/api/editor-only",
                get(|ctx: AppCtx| async move {
                    ctx.require_role("editor").await?;
                    ctx.require_permission("billing:invoice:read").await?;
                    Ok::<_, AppErr>("ok")
                }),
            );
            router.route(
                "/api/sso-role-only",
                get(|ctx: AppCtx| async move {
                    ctx.require_role("sso_member").await?;
                    Ok::<_, AppErr>("ok")
                }),
            );
            router.route(
                "/api/forbidden",
                get(|ctx: AppCtx| async move {
                    ctx.require_role("super_admin").await?;
                    Ok::<_, AppErr>("ok")
                }),
            );
        })
        .start()
        .await
        .expect("start stateless spoke with http handlers");
    let spoke_addr = spoke.http_addr();

    let hub_cfg = mesh_config(
        PSK_PRIMARY,
        &[],
        &[],
        "hub-http-1",
        vec![("billing", vec![mesh_url(spoke_addr)])],
    );
    let mut hub = PluginHarness::new()
        .config_override("app.slug", "hub")
        .config_override("app.key", APP_KEY_B64)
        .plugin(LivecellPlugin::new())
        .plugin(
            MeshPlugin::new()
                .with_config(hub_cfg)
                .with_iam_hub(hub_iam.clone()),
        )
        .plugin(
            FlyAccountPlugin::stateless_spoke("/account", "/admin")
                .unwrap()
                .with_sso(sso_spoke_config()),
        )
        .boot()
        .await
        .expect("boot hub");

    let hub_ctx = AppCtx::new(hub.app_state());
    let spoke_ctx = spoke.app().clone();
    wait_for_peers(&hub_ctx, "billing", 1).await;
    wait_for_peers(&spoke_ctx, "hub", 1).await;

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let claims = StatelessSsoClaims::new("42", now - 5, now + 300)
        .with_tenant("t1")
        .with_roles(["sso_member"]);
    let cookie = seal_sso_cookie("kxed_sso", &claims);

    let client = reqwest::Client::new();
    let whoami = client
        .get(format!("http://{spoke_addr}/api/whoami"))
        .header("cookie", &cookie)
        .send()
        .await
        .expect("GET /api/whoami");
    assert_eq!(whoami.status(), axum::http::StatusCode::OK);
    let body: serde_json::Value = whoami.json().await.expect("whoami json");
    assert_eq!(body["roles"], serde_json::json!(["editor", "sso_member"]));
    assert_eq!(
        body["permissions"],
        serde_json::json!(["billing:invoice:read", "billing:invoice:write"])
    );

    let editor_res = client
        .get(format!("http://{spoke_addr}/api/editor-only"))
        .header("cookie", &cookie)
        .send()
        .await
        .expect("GET /api/editor-only");
    assert_eq!(editor_res.status(), axum::http::StatusCode::OK);

    let sso_res = client
        .get(format!("http://{spoke_addr}/api/sso-role-only"))
        .header("cookie", &cookie)
        .send()
        .await
        .expect("GET /api/sso-role-only");
    assert_eq!(sso_res.status(), axum::http::StatusCode::OK);

    let forbidden_res = client
        .get(format!("http://{spoke_addr}/api/forbidden"))
        .header("cookie", &cookie)
        .send()
        .await
        .expect("GET /api/forbidden");
    assert_eq!(forbidden_res.status(), axum::http::StatusCode::FORBIDDEN);

    spoke.shutdown().await.unwrap();
    hub.shutdown().await.unwrap();
}
