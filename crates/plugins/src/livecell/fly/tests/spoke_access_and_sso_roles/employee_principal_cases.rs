use super::{biz_router, test_spoke_sso, SPOKE_BIZ_ACTIONS};
use crate::auth::{EntityStore, MemoryEntityStore, StoredEdge, StoredEntity};
use crate::livecell::fly::sso_stateless::{now_unix, StatelessSsoClaims, StatelessSsoRuntime};
use crate::livecell::fly::tests::sso::{b64_key, send};
use crate::livecell::{fly_access_schema_fragment, FlyAccountPlugin, FlyAccounts, Tenancy};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use kxed_core::audit::Actor;
use kxed_core::auth::{ActionSchema, EntityTypeSchema, EntityUid, SchemaFragment};
use kxed_core::testing::PluginHarness;
use kxed_core::GuardName;
use kxed_livecell::fly::PanelAccess;
use std::sync::Arc;
use std::time::Duration;

fn employee_authsync_schema() -> SchemaFragment {
    let mut fragment = SchemaFragment::new(None)
        .with_entity(EntityTypeSchema::new("Employee").with_member_of(["Group", "AppRole", "Role"]))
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

async fn seed_employee_graph(store: &MemoryEntityStore) {
    let sys = Actor::system();
    let aping = EntityUid::new("Employee", "aping").unwrap();
    let bob = EntityUid::new("Employee", "bob").unwrap();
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
        seed_employee_graph(&store).await;

        let mut sso = test_spoke_sso(91);
        if matches!(mode, Mode::SsoConfig) {
            sso = sso.with_principal_type("Employee");
        }

        let mut fly = FlyAccountPlugin::stateless_spoke("/account", "/admin/work")
            .unwrap()
            .with_tenancy(Tenancy::Single)
            .with_sso(sso.clone())
            .with_entity_store(store)
            .with_schema_fragment(employee_authsync_schema())
            .with_schema_fragment(fly_access_schema_fragment())
            .with_policies(EMPLOYEE_APPROLE_POLICY);
        if matches!(mode, Mode::SpokeBuilder) {
            fly = fly.with_principal_type("Employee");
        }
        if matches!(mode, Mode::ClaimsHeader) {
            // 同时包含 user 实体以关闭 Schema 自动推断，纯测试 Cookie 载荷携带 principal_type。
            fly = fly.with_schema_fragment(
                SchemaFragment::new(None).with_entity(EntityTypeSchema::new("user")),
            );
        }

        let mut harness = PluginHarness::new()
            .config_override("app.slug", slug)
            .config_override("app.key", b64_key(92).as_str())
            .config_override("session.cookie.secure", false);
        if matches!(mode, Mode::AuthConfig) {
            harness = harness.config_override("auth.principal_type", "Employee");
        }

        let mut running = harness
            .plugin(fly)
            .boot_http(biz_router(), None)
            .await
            .unwrap();
        let router = running.http().unwrap();
        let accounts = running.state::<FlyAccounts>().unwrap();

        let claim_pt = matches!(mode, Mode::ClaimsHeader).then_some("Employee");
        // 普通员工 aping：无 superadmin/owner 角色，仅通过 Employee -> Group -> AppRole 链授权。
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
            "{slug}: non-superadmin Employee aping must pass SpokeBiz::View: {body}"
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
            "{slug}: Employee::aping must be allowed Fly::Panel.Access on /admin/work"
        );
        assert!(
            !accounts
                .allows("admin", &aping_viewer, "/admin/secret")
                .await
                .unwrap(),
            "{slug}: Employee::aping must still be denied on unauthorized path"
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
            "{slug}: unauthorized Employee bob must get 403"
        );
        let bob_viewer = StatelessSsoClaims::new("bob", now, now + 3600)
            .with_tenant("default")
            .to_viewer("user");
        assert!(
            !accounts
                .allows("admin", &bob_viewer, "/admin/work")
                .await
                .unwrap(),
            "{slug}: unauthorized Employee bob must be denied Fly::Panel.Access"
        );

        running.shutdown().await.unwrap();
    }
}

#[tokio::test]
async fn stateless_sso_claims_principal_type_unit_and_entity_store_sync() {
    let sso = test_spoke_sso(95).with_principal_type("Employee");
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
        .with_principal_type("Employee")
        .with_roles(["AppRole::\"gw_isobay:operator\""]);
    let viewer = claims.to_viewer("user");
    assert_eq!(viewer.guard(), Some("user"));
    assert_eq!(
        viewer.principal().map(|p| p.to_string()).as_deref(),
        Some("Employee::\"aping\"")
    );

    let token = rt.seal(&claims).unwrap();
    let mut headers = HeaderMap::new();
    headers.insert(
        header::COOKIE,
        HeaderValue::from_str(&format!("kxed_sso={token}")).unwrap(),
    );
    let verified = rt.verify_headers(&headers).await.expect("valid token");
    assert_eq!(verified.principal_type.as_deref(), Some("Employee"));

    let emp_uid = EntityUid::new("Employee", "aping").unwrap();
    let closure = store
        .load_closure(std::slice::from_ref(&emp_uid), now * 1_000_000)
        .await
        .unwrap();
    let emp_entity = closure.iter().find(|e| e.uid == emp_uid).unwrap();
    assert!(emp_entity
        .parents
        .contains(&EntityUid::new("AppRole", "gw_isobay:operator").unwrap()));

    rt.revoke_synced_roles("aping").await;
    let after_revoke = store
        .load_closure(std::slice::from_ref(&emp_uid), now * 1_000_000)
        .await
        .unwrap();
    let emp_after = after_revoke.iter().find(|e| e.uid == emp_uid).unwrap();
    assert!(emp_after.parents.is_empty());
}

struct SpokeLivePage;

impl kxed_livecell::LiveComponent for SpokeLivePage {
    async fn event(
        &mut self,
        _event: kxed_livecell::ComponentEvent,
        _ctx: &mut kxed_livecell::EventCtx<'_>,
    ) -> kxed_livecell::LiveResult {
        Ok(())
    }

    fn render(
        &self,
        _ctx: kxed_livecell::RenderCtx<'_>,
        sink: &mut kxed_livecell::RenderSink<'_>,
    ) {
        sink.buf.push_static("spoke-admin-ok");
    }
}

#[tokio::test]
async fn stateless_spoke_employee_post_livecell_command_returns_200() {
    let store = Arc::new(MemoryEntityStore::new());
    seed_employee_graph(&store).await;
    let sso = test_spoke_sso(96);
    let cookie = seal_claims_cookie(&sso, "aping", None);

    let livecell = crate::livecell::LivecellPlugin::new();
    livecell.runtime().page("/admin", || SpokeLivePage).unwrap();
    let fly = FlyAccountPlugin::stateless_spoke("/account", "/admin")
        .unwrap()
        .with_tenancy(Tenancy::Single)
        .with_sso(sso.clone())
        .with_entity_store(store)
        .with_schema_fragment(employee_authsync_schema())
        .with_schema_fragment(fly_access_schema_fragment())
        .with_policies(EMPLOYEE_APPROLE_POLICY)
        .with_principal_type("Employee");
    let mut running = PluginHarness::new()
        .config_override("app.slug", "emp_livecell_post")
        .config_override("app.key", b64_key(96).as_str())
        .config_override("session.cookie.secure", false)
        .plugin(livecell)
        .plugin(fly)
        .boot_http(axum::Router::new(), None)
        .await
        .unwrap();
    let router = running.http().unwrap();

    let (status, _, _, html) = send(
        &router,
        "GET",
        "/admin",
        Some(cookie.as_str()),
        &[],
        String::new(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "GET /admin failed: {html}");

    let attr = |name: &str| {
        let needle = format!("{name}=\"");
        let start = html
            .find(&needle)
            .unwrap_or_else(|| panic!("missing {name} in {html}"))
            + needle.len();
        html[start..].split('"').next().unwrap().to_string()
    };
    let payload = serde_json::json!({
        "version": 1,
        "connection": attr("data-livecell-connection"),
        "page": attr("data-livecell-page"),
        "csrf": attr("data-livecell-csrf"),
        "guard": attr("data-livecell-guard"),
        "revision": 0,
        "event_id": "evt-1",
        "kind": "event",
        "target": "ping",
        "calls": [{"method": "ping", "params": []}],
    });
    let (post_status, _, _, post_body) = send(
        &router,
        "POST",
        "/_livecell",
        Some(cookie.as_str()),
        &[(header::CONTENT_TYPE, "application/json")],
        payload.to_string(),
    )
    .await;
    assert_eq!(
        post_status,
        StatusCode::OK,
        "POST /_livecell must succeed (not 403) for Employee principal: {post_body}"
    );
    running.shutdown().await.unwrap();
}
