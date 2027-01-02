//! 无状态 SSO 的授权图、首屏与命令使用同一主体。

use super::{SPOKE_BIZ_ACTIONS, biz_router, test_spoke_sso};
use crate::auth::{EntityStore, MemoryEntityStore, StoredEdge, StoredEntity};
use crate::livecell::fly::sso_stateless::{StatelessSsoClaims, StatelessSsoRuntime, now_unix};
use crate::livecell::fly::tests::principal_fixture::{
    PrincipalPage, assert_admin_event, principal_types,
};
use crate::livecell::fly::tests::sso::{b64_key, send};
use crate::livecell::fly::tests::support::Browser;
use crate::livecell::{FlyAccountPlugin, FlyAccounts, Tenancy, fly_access_schema_fragment};
use kxed_core::GuardName;
use kxed_core::audit::Actor;
use kxed_core::auth::{ActionSchema, EntityTypeSchema, EntityUid, SchemaFragment};
use kxed_core::http::{HeaderMap, HeaderValue, StatusCode, header};
use kxed_core::testing::PluginHarness;
use kxed_livecell::fly::PanelAccess;
use std::sync::Arc;
use std::time::Duration;

pub(super) fn employee_authsync_schema(principal_type: &str) -> SchemaFragment {
    let mut fragment = SchemaFragment::new(None)
        .with_entity(
            EntityTypeSchema::new(principal_type).with_member_of(["Group", "AppRole", "Role"]),
        )
        .with_entity(EntityTypeSchema::new("Group").with_member_of(["AppRole"]))
        .with_entity(EntityTypeSchema::new("AppRole"));
    for meta in SPOKE_BIZ_ACTIONS {
        fragment = fragment.with_action(ActionSchema::from_meta(*meta));
    }
    fragment
}

const EMPLOYEE_APPROLE_POLICY: &str = r#"
@id("spoke.employee.panel.operator")
permit(
    principal in AppRole::"gw_isobay:operator",
    action == Fly::Action::"Panel.Access",
    resource == Resource::"admin:/admin/work"
);

@id("spoke.employee.biz.operator")
permit(
    principal in AppRole::"gw_isobay:operator",
    action == SpokeBiz::Action::"View",
    resource
);
"#;

pub(super) async fn seed_employee_graph(store: &MemoryEntityStore, principal_type: &str) {
    let sys = Actor::system();
    let aping = EntityUid::new(principal_type, "aping").unwrap();
    let bob = EntityUid::new(principal_type, "bob").unwrap();
    let ops_group = EntityUid::new("Group", "ops").unwrap();
    let app_role = EntityUid::new("AppRole", "gw_isobay:operator").unwrap();

    for uid in [&aping, &bob, &ops_group, &app_role] {
        store
            .upsert_entity(StoredEntity::new(uid.clone()), &sys, "authsync seed")
            .await
            .unwrap();
    }
    store
        .grant_edge(
            StoredEdge::new(aping, ops_group.clone(), &sys, "authsync emp->group"),
            &sys,
            "authsync emp->group",
        )
        .await
        .unwrap();
    store
        .grant_edge(
            StoredEdge::new(ops_group, app_role, &sys, "authsync group->approle"),
            &sys,
            "authsync group->approle",
        )
        .await
        .unwrap();
}

fn seal_claims_cookie(
    sso: &crate::livecell::FlySsoConfig,
    user_id: &str,
    principal_type: Option<&str>,
) -> String {
    let rt = StatelessSsoRuntime::from_config(
        sso,
        GuardName::new("user").unwrap(),
        false,
        Duration::from_secs(3600),
    )
    .unwrap();
    let now = now_unix().unwrap();
    let mut claims = StatelessSsoClaims::new(user_id, now, now + 3600).with_tenant("default");
    if let Some(pt) = principal_type {
        claims = claims.with_principal_type(pt);
    }
    format!("kxed_sso={}", rt.seal(&claims).unwrap())
}

#[tokio::test]
async fn employee_entity_graph_allows_non_superadmin_via_stateless_sso_principal_type() {
    for principal_type in ["Employee", "AdminUser", "User"] {
        Box::pin(check_role_graph(principal_type)).await;
    }
}

async fn check_role_graph(principal_type: &str) {
    #[derive(Clone, Copy)]
    enum Mode {
        SpokeBuilder,
        SsoConfig,
        AuthConfig,
        SchemaAutoInfer,
        ClaimsHeader,
    }

    for (slug, mode) in [
        ("emp_builder", Mode::SpokeBuilder),
        ("emp_sso_cfg", Mode::SsoConfig),
        ("emp_auth_cfg", Mode::AuthConfig),
        ("emp_schema_infer", Mode::SchemaAutoInfer),
        ("emp_claims", Mode::ClaimsHeader),
    ] {
        let store = Arc::new(MemoryEntityStore::new());
        seed_employee_graph(&store, principal_type).await;

        let mut sso = test_spoke_sso(91);
        if matches!(mode, Mode::SsoConfig) {
            sso = sso.with_principal_type(principal_type);
        }

        let mut fly = FlyAccountPlugin::stateless_spoke("/account", "/admin/work")
            .unwrap()
            .with_tenancy(Tenancy::Single)
            .with_sso(sso.clone())
            .with_entity_store(store)
            .with_schema_fragment(employee_authsync_schema(principal_type))
            .with_schema_fragment(fly_access_schema_fragment())
            .with_policies(EMPLOYEE_APPROLE_POLICY);
        if matches!(mode, Mode::SpokeBuilder) {
            fly = fly.with_principal_type(principal_type);
        }
        if !matches!(mode, Mode::SchemaAutoInfer) {
            // 没有 user 时自动推断会掩盖显式配置丢失。
            fly = fly.with_schema_fragment(
                SchemaFragment::new(None).with_entity(EntityTypeSchema::new("user")),
            );
        }

        let mut harness = PluginHarness::new()
            .config_override("app.slug", slug)
            .config_override("app.key", b64_key(92).as_str())
            .config_override("session.cookie.secure", false);
        if matches!(mode, Mode::AuthConfig) {
            harness = harness.config_override("auth.principal_type", principal_type);
        }

        let mut running = harness
            .plugin(fly)
            .boot_http(biz_router(), None)
            .await
            .unwrap();
        let router = running.http().unwrap();
        let accounts = running.state::<FlyAccounts>().unwrap();

        let claim_pt = matches!(mode, Mode::ClaimsHeader).then_some(principal_type);
        // 普通员工 aping：无 superadmin/owner 角色，仅通过主体到 Group 再到 AppRole 的关联授权。
        let aping_cookie = seal_claims_cookie(&sso, "aping", claim_pt);
        let (status, _, _, body) = send(
            &router,
            "GET",
            "/api/view",
            Some(&aping_cookie),
            &[],
            String::new(),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::OK,
            "{slug} {principal_type}: non-superadmin aping must pass SpokeBiz::View: {body}"
        );

        let now = now_unix().unwrap();
        let mut aping_claims =
            StatelessSsoClaims::new("aping", now, now + 3600).with_tenant("default");
        if let Some(pt) = claim_pt {
            aping_claims = aping_claims.with_principal_type(pt);
        }
        let aping_viewer = aping_claims.to_viewer("user");
        assert!(
            accounts
                .allows("admin", &aping_viewer, "/admin/work")
                .await
                .unwrap(),
            "{slug} {principal_type}: aping must be allowed Fly::Panel.Access on /admin/work"
        );
        assert!(
            !accounts
                .allows("admin", &aping_viewer, "/admin/secret")
                .await
                .unwrap(),
            "{slug} {principal_type}: aping must still be denied on unauthorized path"
        );

        // 未获授 AppRole 的普通员工 bob 仍被拒绝。
        let bob_cookie = seal_claims_cookie(&sso, "bob", claim_pt);
        let (status, _, _, _) = send(
            &router,
            "GET",
            "/api/view",
            Some(&bob_cookie),
            &[],
            String::new(),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::FORBIDDEN,
            "{slug} {principal_type}: unauthorized bob must get 403"
        );
        let bob_viewer = StatelessSsoClaims::new("bob", now, now + 3600)
            .with_tenant("default")
            .to_viewer("user");
        assert!(
            !accounts
                .allows("admin", &bob_viewer, "/admin/work")
                .await
                .unwrap(),
            "{slug} {principal_type}: unauthorized bob must be denied Fly::Panel.Access"
        );

        running.shutdown().await.unwrap();
    }
}

#[tokio::test]
async fn stateless_sso_claims_principal_type_unit_and_entity_store_sync() {
    for principal_type in principal_types() {
        check_synced_roles(&principal_type).await;
    }
}

async fn check_synced_roles(principal_type: &str) {
    let sso = test_spoke_sso(95).with_principal_type(principal_type);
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
    let claims = StatelessSsoClaims::new("aping", now, now + 300)
        .with_principal_type(principal_type)
        .with_roles(["AppRole::\"gw_isobay:operator\""]);
    let viewer = claims.to_viewer("user");
    assert_eq!(viewer.guard(), Some("user"));
    let emp_uid = EntityUid::new(principal_type, "aping").unwrap();
    assert_eq!(viewer.principal().as_ref(), Some(&emp_uid));
    assert_eq!(emp_uid.to_string(), format!("{principal_type}::\"aping\""));

    let token = rt.seal(&claims).unwrap();
    let mut headers = HeaderMap::new();
    headers.insert(
        header::COOKIE,
        HeaderValue::from_str(&format!("kxed_sso={token}")).unwrap(),
    );
    let verified = rt.verify_headers(&headers).await.expect("valid token");
    assert_eq!(verified.principal_type.as_deref(), Some(principal_type));
    let closure = store
        .load_closure(std::slice::from_ref(&emp_uid), now * 1_000_000)
        .await
        .unwrap();
    let emp_entity = closure.iter().find(|e| e.uid == emp_uid).unwrap();
    assert!(
        emp_entity
            .parents
            .contains(&EntityUid::new("AppRole", "gw_isobay:operator").unwrap())
    );

    rt.revoke_synced_roles("aping").await;
    let after_revoke = store
        .load_closure(std::slice::from_ref(&emp_uid), now * 1_000_000)
        .await
        .unwrap();
    let emp_after = after_revoke.iter().find(|e| e.uid == emp_uid).unwrap();
    assert!(emp_after.parents.is_empty());
}

#[tokio::test]
async fn stateless_spoke_preserves_typed_principal_in_livecell_command() {
    for principal_type in principal_types().filter(|pt| !pt.contains("::")) {
        for from_cookie in [false, true] {
            Box::pin(check_command(&principal_type, from_cookie)).await;
        }
    }
}

async fn check_command(principal_type: &str, from_cookie: bool) {
    let store = Arc::new(MemoryEntityStore::new());
    seed_employee_graph(&store, principal_type).await;
    let sso = test_spoke_sso(96);
    let cookie = seal_claims_cookie(&sso, "aping", from_cookie.then_some(principal_type));

    let livecell = crate::livecell::LivecellPlugin::new();
    livecell.runtime().page("/admin", || PrincipalPage).unwrap();
    let fly = FlyAccountPlugin::stateless_spoke("/account", "/admin")
        .unwrap()
        .with_tenancy(Tenancy::Single)
        .with_sso(sso)
        .with_entity_store(store)
        .with_schema_fragment(employee_authsync_schema(principal_type))
        .with_schema_fragment(fly_access_schema_fragment())
        .with_policies(EMPLOYEE_APPROLE_POLICY);
    let fly = if from_cookie {
        fly.with_schema_fragment(
            SchemaFragment::new(None).with_entity(EntityTypeSchema::new("user")),
        )
    } else {
        fly.with_principal_type(principal_type)
    };
    let mut running = PluginHarness::new()
        .config_override("app.slug", "emp_livecell_post")
        .config_override("app.key", b64_key(96).as_str())
        .config_override("session.cookie.secure", false)
        .plugin(livecell)
        .plugin(fly)
        .boot_http(kxed_core::http::Router::new(), None)
        .await
        .unwrap();
    let mut browser = Browser {
        router: running.http().unwrap(),
        cookie: Some(cookie),
    };
    let expected = EntityUid::new(principal_type, "aping").unwrap();
    assert_admin_event(&mut browser, &expected, None).await;
    running.shutdown().await.unwrap();
}
