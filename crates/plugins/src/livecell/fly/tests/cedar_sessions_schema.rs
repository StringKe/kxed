//! 回归验证：`/account/sessions` 在真实 `CedarAuthorizer` + 宿主 `Panel` + 共享 `EntityStore`（含跨应用实体/边/扩展属性与嵌套 Group/Role）下
//! 严格通过 Cedar schema validation、正确渲染宿主 Panel 壳层且不产生任何 WARN。

use super::seaorm::{Migrator, PASSWORD, TOTP_KEY};
use super::support::Browser;
use crate::auth::{CedarAuthorizer, StoredEdge, StoredEntity};
use crate::livecell::{FlyAccountPlugin, FlyAccounts, LivecellPlugin, Tenancy};
use crate::seaorm::{MigrationLock, SeaOrmPlugin};
use axum::http::StatusCode;
use axum::Router;
use kxed_core::audit::Actor;
use kxed_core::auth::{AttrValue, EntityTypeSchema, EntityUid, SchemaFragment};
use kxed_core::testing::PluginHarness;
use kxed_livecell::fly::account::NewAccount;
use kxed_livecell::fly::Panel;
use kxed_livecell::sdui::Brand;
use kxed_livecell::{LiveComponent, RenderCtx, RenderSink};
use std::sync::Arc;

struct HomePage;

impl LiveComponent for HomePage {
    fn render(&self, _ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_static("home");
    }
}

const ADMIN_POLICY: &str = r#"
@id("admin.manage-users")
permit(
    principal in Role::"admin",
    action == Account::Action::"ManageUsers",
    resource
);

@id("admin.manage-members")
permit(
    principal in Role::"admin",
    action == Account::Action::"ManageMembers",
    resource
);
"#;

#[tokio::test]
async fn account_sessions_passes_cedar_schema_validation_with_zero_warn() {
    let livecell = LivecellPlugin::new();
    let runtime = livecell.runtime();
    let fly = FlyAccountPlugin::seaorm("/account", "/admin", super::seaorm::tables())
        .unwrap()
        .with_schema_fragment(
            SchemaFragment::new(None)
                .with_entity(EntityTypeSchema::new("Employee").with_member_of(["Group", "Role"])),
        )
        .with_policies(ADMIN_POLICY)
        .with_tenancy(Tenancy::Single)
        .with_panels(move |panels| {
            let users = panels.accounts().users_resource()?;
            let members = panels.accounts().members_resource()?;
            Panel::new("admin", "/admin", panels.accounts().clone())
                .brand(Brand::make("Acme Cedar Admin").url("/admin"))
                .page("", "Home", || HomePage)
                .resource(users)
                .resource(members)
                .register(&runtime)?;
            Ok(())
        });

    let mut running = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("fly.accounts.totp_key", TOTP_KEY)
        .plugin(SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("fly.sessions.cedar")))
        .plugin(fly)
        .plugin(livecell)
        .boot_http(Router::new(), None)
        .await
        .unwrap();

    let accounts = running.state::<FlyAccounts>().unwrap();
    let admin = accounts.admin().unwrap();
    let alice_id = admin
        .create_user(NewAccount {
            username: "alice",
            display_name: "Alice",
            password: PASSWORD,
        })
        .await
        .unwrap();
    // 成员角色应自动按推断出的 principal_type = Employee 同步到 EntityStore
    admin.add_member(alice_id, "admin").await.unwrap();

    // 在共享 EntityStore 中写入跨应用实体类型、嵌套 Group->Role 边与未在当前 Schema 声明的扩展属性
    let cedar = running.state::<Arc<CedarAuthorizer>>().unwrap();
    let store = cedar.store();
    let actor = Actor::system();
    let emp_uid = EntityUid::new("Employee", alice_id.to_string()).unwrap();
    store
        .upsert_entity(
            StoredEntity::new(emp_uid.clone())
                .with_attr("email", AttrValue::String("alice@acme.test".to_owned()))
                .with_attr("department", AttrValue::String("platform".to_owned())),
            &actor,
            "seed shared employee attrs",
        )
        .await
        .unwrap();
    let ops_group = EntityUid::new("Group", "ops").unwrap();
    let admin_role = EntityUid::new("Role", "admin").unwrap();
    let cross_app_role = EntityUid::new("AppRole", "erp:operator").unwrap();
    store
        .grant_edge(
            StoredEdge::new(emp_uid.clone(), ops_group.clone(), &actor, "group"),
            &actor,
            "group",
        )
        .await
        .unwrap();
    store
        .grant_edge(
            StoredEdge::new(ops_group, admin_role, &actor, "group-role"),
            &actor,
            "group-role",
        )
        .await
        .unwrap();
    store
        .grant_edge(
            StoredEdge::new(emp_uid, cross_app_role, &actor, "cross-app"),
            &actor,
            "cross-app",
        )
        .await
        .unwrap();

    let mut browser = Browser {
        router: running.http().unwrap(),
        cookie: None,
    };
    let login_page = browser.get("/account/login").await;
    let reply = browser
        .post(
            "/account/login",
            &login_page.csrf(),
            &[("username", "alice"), ("password", PASSWORD)],
        )
        .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);

    let (warns, _guard) = crate::livecell::warn_count::WarnCount::install();
    let sessions_page = browser.get("/account/sessions").await;
    assert_eq!(
        sessions_page.status,
        StatusCode::OK,
        "{}",
        sessions_page.html
    );
    assert!(
        sessions_page.html.contains("Acme Cedar Admin"),
        "sessions page must render with host panel frame rather than degraded fallback: {}",
        sessions_page.html
    );
    assert_eq!(
        warns.count(),
        0,
        "GET /account/sessions must emit zero WARN logs (especially no Cedar schema validation warnings)"
    );
    running.shutdown().await.unwrap();
}
