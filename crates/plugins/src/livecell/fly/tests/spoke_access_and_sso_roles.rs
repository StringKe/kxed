//! Item 2 (`allows_mesh_iam_spoke` / `mesh_accessible_apps`) 与 Item 3 (`StatelessSsoClaims` 角色 -> `EntityStore` 映射) 单元测试。

use super::sso::{b64_key, send};
use crate::auth::{CedarAuthorizer, EntityStore, MemoryEntityStore};
use crate::livecell::fly::sso_stateless::{now_unix, StatelessSsoClaims, StatelessSsoRuntime};
use crate::livecell::{
    fly_access_schema_fragment, FlyAccountPlugin, FlyAccounts, FlySsoConfig, Tenancy,
};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::routing::get;
use axum::Router;
use kxed_core::auth::{
    ActionMeta, ActionSchema, ActionSet, Authorizer, AuthzDecision, AuthzError, AuthzRequest,
    BoxFuture, EntityTypeSchema, EntityUid, FilterPlan, FilterRequest, PrincipalUid,
    SchemaFragment,
};
use kxed_core::testing::PluginHarness;
use kxed_core::{AppCtx, AppErr, GuardName, SecretString};
use kxed_livecell::fly::{AppLink, PanelAccess};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq)]
enum SpokeBizAction {
    View,
    Manage,
}

const SPOKE_BIZ_ACTIONS: &[ActionMeta] = &[
    ActionMeta {
        id: "SpokeBiz::View",
        namespace: "SpokeBiz",
        name: "View",
        resource_type: None,
        read: true,
        write: false,
        sensitive: false,
    },
    ActionMeta {
        id: "SpokeBiz::Manage",
        namespace: "SpokeBiz",
        name: "Manage",
        resource_type: None,
        read: false,
        write: true,
        sensitive: false,
    },
];

impl ActionSet for SpokeBizAction {
    const NAMESPACE: &'static str = "SpokeBiz";

    fn action_meta(self) -> ActionMeta {
        match self {
            Self::View => SPOKE_BIZ_ACTIONS[0],
            Self::Manage => SPOKE_BIZ_ACTIONS[1],
        }
    }

    fn all_actions() -> &'static [ActionMeta] {
        SPOKE_BIZ_ACTIONS
    }
}

fn spoke_biz_schema() -> SchemaFragment {
    let mut fragment = SchemaFragment::new(None)
        .with_entity(EntityTypeSchema::new("user").with_member_of(["Role", "AppRole"]))
        .with_entity(EntityTypeSchema::new("AppRole"));
    for meta in SPOKE_BIZ_ACTIONS {
        fragment = fragment.with_action(ActionSchema::from_meta(*meta));
    }
    fragment
}

const SPOKE_BIZ_POLICY: &str = r#"
@id("spoke.panel.admin")
permit(
    principal in Role::"admin",
    action == Fly::Action::"Panel.Access",
    resource
);

@id("spoke.panel.viewer.work")
permit(
    principal in Role::"viewer",
    action == Fly::Action::"Panel.Access",
    resource == Resource::"admin:/admin/work"
);

@id("spoke.app.hub")
permit(
    principal in Role::"viewer",
    action == Fly::Action::"App.Access",
    resource == Resource::"app:hub"
);

@id("spoke.app.orders")
permit(
    principal in Role::"viewer",
    action == Fly::Action::"App.Access",
    resource == Resource::"app:orders"
);

@id("spoke.app.evil")
permit(
    principal in Role::"viewer",
    action == Fly::Action::"App.Access",
    resource == Resource::"app:evil"
);

@id("spoke.biz.admin.manage")
permit(
    principal in Role::"admin",
    action == SpokeBiz::Action::"Manage",
    resource
);

@id("spoke.biz.admin.view")
permit(
    principal in Role::"admin",
    action == SpokeBiz::Action::"View",
    resource
);

@id("spoke.biz.viewer.view")
permit(
    principal in Role::"viewer",
    action == SpokeBiz::Action::"View",
    resource
);

@id("spoke.biz.approle.manage")
permit(
    principal in AppRole::"gw_igaming:finance",
    action == SpokeBiz::Action::"Manage",
    resource
);
"#;

async fn biz_manage(ctx: AppCtx) -> Result<&'static str, AppErr> {
    ctx.auth().authorize_action(SpokeBizAction::Manage).await?;
    Ok("managed")
}

async fn biz_view(ctx: AppCtx) -> Result<&'static str, AppErr> {
    ctx.auth().authorize_action(SpokeBizAction::View).await?;
    Ok("viewed")
}

fn biz_router() -> Router {
    Router::new()
        .route("/api/manage", get(biz_manage))
        .route("/api/view", get(biz_view))
}

fn test_spoke_sso(key_seed: u8) -> FlySsoConfig {
    FlySsoConfig::enabled()
        .with_stateless(true)
        .with_cookie_name("kxed_sso")
        .with_cookie_domain(".example.com")
        .with_cookie_key(SecretString::from(b64_key(key_seed)))
        .with_login_url("https://hub.example.com/account/login")
        .with_allowed_redirect_hosts(["spoke.example.com"])
}

fn seal_sso_cookie(sso: &FlySsoConfig, user_id: &str, tenant: &str, roles: &[&str]) -> String {
    let rt = StatelessSsoRuntime::from_config(
        sso,
        GuardName::new("user").unwrap(),
        false,
        Duration::from_secs(3600),
    )
    .unwrap();
    let now = now_unix().unwrap();
    let claims = StatelessSsoClaims::new(user_id, now, now + 3600)
        .with_tenant(tenant)
        .with_roles(roles.iter().copied());
    let token = rt.seal(&claims).unwrap();
    format!("kxed_sso={token}")
}

/// 模拟求值报错的 Authorizer，用于验证 fail-closed 行为。
struct ErroringAuthorizer;

impl Authorizer for ErroringAuthorizer {
    fn inspect<'a>(
        &'a self,
        _request: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        Box::pin(async { Err(AuthzError::Unavailable("cedar engine unavailable".into())) })
    }

    fn plan_filter<'a>(
        &'a self,
        _request: &'a FilterRequest,
    ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
        Box::pin(async { Err(AuthzError::Unavailable("cedar engine unavailable".into())) })
    }
}

/// 模拟返回带 errors 的 AuthzDecision（即便 allowed=true 也必须被 enforce_fail_closed 判拒）。
struct EvalErrorDecisionAuthorizer;

impl Authorizer for EvalErrorDecisionAuthorizer {
    fn inspect<'a>(
        &'a self,
        _request: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        Box::pin(async {
            let mut decision = AuthzDecision::allow(vec!["buggy".into()], 1);
            decision.errors.push("attribute missing".into());
            Ok(decision)
        })
    }

    fn plan_filter<'a>(
        &'a self,
        _request: &'a FilterRequest,
    ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
        Box::pin(async { Err(AuthzError::Internal("not used".into())) })
    }
}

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
    let _ = send(&router, "GET", "/api/view", Some(&cookie), &[], String::new()).await;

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
    assert!(!allowed, "spoke panel access without permit policy must deny");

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
        ("err_authz", Arc::new(ErroringAuthorizer) as Arc<dyn Authorizer>),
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
            .with_accessible_apps([AppLink::new("Hub", "https://hub.example.com/admin").slug("hub")]);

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
        let _ = send(&router, "GET", "/api/view", Some(&cookie), &[], String::new()).await;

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
    assert!(accounts
        .allows("admin", &viewer, "/admin/work")
        .await
        .unwrap());
    assert!(!accounts
        .allows("admin", &viewer, "/admin/secret")
        .await
        .unwrap());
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
    assert!(accounts
        .allows("admin", &admin_viewer, "/admin/secret")
        .await
        .unwrap());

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
    assert!(!accounts
        .allows("admin", &guest_viewer, "/admin/work")
        .await
        .unwrap());
    assert!(accounts.accessible_apps(&guest_viewer).await.is_empty());

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn stateless_sso_roles_sync_to_entity_store_supports_authorize_downgrade_and_revocation() {
    let revoked = Arc::new(AtomicBool::new(false));
    let revoked_flag = revoked.clone();
    let sso = test_spoke_sso(71).with_revocation_check(move |_claims| {
        let flag = revoked_flag.clone();
        async move { flag.load(Ordering::SeqCst) }
    });

    let fly = FlyAccountPlugin::stateless_spoke("/account", "/admin/work")
        .unwrap()
        .with_tenancy(Tenancy::Single)
        .with_sso(sso.clone())
        .with_schema_fragment(spoke_biz_schema())
        .with_schema_fragment(fly_access_schema_fragment())
        .with_policies(SPOKE_BIZ_POLICY);

    let mut running = PluginHarness::new()
        .config_override("app.slug", "spoke_sso_roles")
        .config_override("app.key", b64_key(72).as_str())
        .config_override("session.cookie.secure", false)
        .plugin(fly)
        .boot_http(biz_router(), None)
        .await
        .unwrap();

    let router = running.http().unwrap();

    // 1. 携带 admin 角色 Cookie：Manage 与 View 均放行（200）。
    let admin_cookie = seal_sso_cookie(&sso, "500", "default", &["admin"]);
    let (s, _, _, body) = send(
        &router,
        "GET",
        "/api/manage",
        Some(&admin_cookie),
        &[],
        String::new(),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "admin SSO cookie must allow Manage: {body}");
    let (s, _, _, _) = send(
        &router,
        "GET",
        "/api/view",
        Some(&admin_cookie),
        &[],
        String::new(),
    )
    .await;
    assert_eq!(s, StatusCode::OK);

    // 2. 同一用户换发降级后的 viewer Cookie：旧 Role::"admin" 边必须被撤销，Manage 立即 403，View 仍 200。
    let viewer_cookie = seal_sso_cookie(&sso, "500", "default", &["viewer"]);
    let (s, _, _, _) = send(
        &router,
        "GET",
        "/api/manage",
        Some(&viewer_cookie),
        &[],
        String::new(),
    )
    .await;
    assert_eq!(
        s,
        StatusCode::FORBIDDEN,
        "downgraded viewer SSO cookie must revoke admin edge and deny Manage"
    );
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

    // 3. 支持显式 Cedar 实体类型角色（如 AppRole::gw_igaming:finance）。
    let approle_cookie = seal_sso_cookie(&sso, "501", "default", &["AppRole::gw_igaming:finance"]);
    let (s, _, _, body) = send(
        &router,
        "GET",
        "/api/manage",
        Some(&approle_cookie),
        &[],
        String::new(),
    )
    .await;
    assert_eq!(
        s,
        StatusCode::OK,
        "explicit AppRole in SSO claims must allow Manage: {body}"
    );

    // 4. 撤销钩子生效后：请求返回 401，且 EntityStore 中该用户的 SSO 角色边被同步撤销。
    revoked.store(true, Ordering::SeqCst);
    let (s, _, _, _) = send(
        &router,
        "GET",
        "/api/view",
        Some(&viewer_cookie),
        &[],
        String::new(),
    )
    .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);

    let cedar = running.state::<Arc<CedarAuthorizer>>().unwrap();
    let decision = cedar
        .inspect(&AuthzRequest::for_action(
            PrincipalUid::new("user", "500").unwrap(),
            SpokeBizAction::View,
        ))
        .await
        .unwrap();
    assert!(
        !decision.is_allowed(),
        "revoked stateless SSO user must have synced role edges removed from EntityStore"
    );

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn stateless_sso_runtime_unit_syncs_and_revokes_roles_with_ttl_in_entity_store() {
    let sso = test_spoke_sso(81);
    let store = Arc::new(MemoryEntityStore::new());
    let rt = StatelessSsoRuntime::from_config(
        &sso,
        GuardName::new("user").unwrap(),
        false,
        Duration::from_secs(3600),
    )
    .unwrap()
    .with_entity_store(store.clone());

    let now = now_unix().unwrap();
    let claims = StatelessSsoClaims::new("900", now, now + 120)
        .with_roles(["admin", "AppRole::\"gw_hub:super_admin\""]);
    let token = rt.seal(&claims).unwrap();
    let mut headers = HeaderMap::new();
    headers.insert(
        header::COOKIE,
        HeaderValue::from_str(&format!("kxed_sso={token}")).unwrap(),
    );

    let verified = rt.verify_headers(&headers).await.expect("valid token");
    assert_eq!(verified.user_id, "900");

    let user_uid = EntityUid::new("user", "900").unwrap();
    let closure = store
        .load_closure(std::slice::from_ref(&user_uid), now * 1_000_000)
        .await
        .unwrap();
    let user_entity = closure.iter().find(|e| e.uid == user_uid).unwrap();
    assert!(user_entity
        .parents
        .contains(&EntityUid::new("Role", "admin").unwrap()));
    assert!(user_entity
        .parents
        .contains(&EntityUid::new("AppRole", "gw_hub:super_admin").unwrap()));

    // 超过 Cookie exp 后，EntityStore 闭包不再返回过期的 SSO 角色边。
    let expired_closure = store
        .load_closure(std::slice::from_ref(&user_uid), (now + 121) * 1_000_000)
        .await
        .unwrap();
    let expired_entity = expired_closure.iter().find(|e| e.uid == user_uid).unwrap();
    assert!(expired_entity.parents.is_empty());

    // 主动撤销后立即清除。
    rt.revoke_synced_roles("900").await;
    let after_revoke = store
        .load_closure(std::slice::from_ref(&user_uid), now * 1_000_000)
        .await
        .unwrap();
    let after_entity = after_revoke.iter().find(|e| e.uid == user_uid).unwrap();
    assert!(after_entity.parents.is_empty());
}

#[tokio::test]
async fn fly_accounts_verify_sso_cookie_and_headers_enforce_signature_expiry_and_revocation() {
    let revoked = Arc::new(AtomicBool::new(false));
    let revoked_flag = revoked.clone();
    let sso = test_spoke_sso(88).with_revocation_check(move |_claims| {
        let flag = revoked_flag.clone();
        async move { flag.load(Ordering::SeqCst) }
    });

    let fly = FlyAccountPlugin::stateless_spoke("/account", "/admin/work")
        .unwrap()
        .with_tenancy(Tenancy::Single)
        .with_sso(sso.clone());

    let mut running = PluginHarness::new()
        .config_override("app.slug", "spoke_verify_cookie")
        .config_override("app.key", b64_key(89).as_str())
        .config_override("session.cookie.secure", false)
        .plugin(fly)
        .boot_http(biz_router(), None)
        .await
        .unwrap();

    let accounts = running
        .state::<crate::livecell::fly::FlyAccounts>()
        .expect("FlyAccounts state");

    let rt = StatelessSsoRuntime::from_config(
        &sso,
        GuardName::new("user").unwrap(),
        false,
        Duration::from_secs(3600),
    )
    .unwrap();
    let now = now_unix().unwrap();
    let valid_claims = StatelessSsoClaims::new("777", now - 5, now + 300)
        .with_tenant("default")
        .with_roles(["admin", "AppRole::\"gw_hub:ops\""]);
    let valid_token = rt.seal(&valid_claims).unwrap();

    // 1. 合法 SSO Cookie 值 -> Some(StatelessSsoClaims)，包含主体/租户/角色。
    let verified = accounts
        .verify_sso_cookie(&valid_token)
        .await
        .expect("valid SSO cookie must verify");
    assert_eq!(verified.user_id, "777");
    assert_eq!(verified.tenant.as_deref(), Some("default"));
    assert_eq!(
        verified.roles,
        vec!["admin".to_owned(), "AppRole::\"gw_hub:ops\"".to_owned()]
    );

    // 2. 合法 HeaderMap -> verify_sso_headers 返回相同 claims；缺失 Cookie 返回 None。
    let mut headers = HeaderMap::new();
    headers.insert(
        header::COOKIE,
        HeaderValue::from_str(&format!("other=1; kxed_sso={valid_token}")).unwrap(),
    );
    let from_headers = accounts
        .verify_sso_headers(&headers)
        .await
        .expect("valid Cookie header must verify");
    assert_eq!(from_headers.user_id, "777");
    assert!(accounts.verify_sso_headers(&HeaderMap::new()).await.is_none());

    // 3. 空 Cookie / 篡改密文 / 不同密钥 / 不同 cookie_name 均返回 None。
    assert!(accounts.verify_sso_cookie("").await.is_none());
    assert!(accounts.verify_sso_cookie("   ").await.is_none());
    let mut tampered = valid_token.clone();
    let replacement = if tampered.ends_with('A') { 'B' } else { 'A' };
    tampered.pop();
    tampered.push(replacement);
    assert!(accounts.verify_sso_cookie(&tampered).await.is_none());

    let other_key_rt = StatelessSsoRuntime::from_config(
        &test_spoke_sso(90),
        GuardName::new("user").unwrap(),
        false,
        Duration::from_secs(3600),
    )
    .unwrap();
    let wrong_key_token = other_key_rt.seal(&valid_claims).unwrap();
    assert!(accounts.verify_sso_cookie(&wrong_key_token).await.is_none());

    let other_name_sso = test_spoke_sso(88).with_cookie_name("other_sso");
    let other_name_rt = StatelessSsoRuntime::from_config(
        &other_name_sso,
        GuardName::new("user").unwrap(),
        false,
        Duration::from_secs(3600),
    )
    .unwrap();
    let wrong_name_token = other_name_rt.seal(&valid_claims).unwrap();
    assert!(accounts.verify_sso_cookie(&wrong_name_token).await.is_none());

    // 4. 过期票据返回 None。
    let expired_claims = StatelessSsoClaims::new("777", now - 600, now - 1)
        .with_tenant("default")
        .with_roles(["admin"]);
    let expired_token = rt.seal(&expired_claims).unwrap();
    assert!(accounts.verify_sso_cookie(&expired_token).await.is_none());

    // 5. 撤销钩子生效后返回 None。
    revoked.store(true, Ordering::SeqCst);
    assert!(accounts.verify_sso_cookie(&valid_token).await.is_none());
    assert!(accounts.verify_sso_headers(&headers).await.is_none());

    running.shutdown().await.unwrap();
}
