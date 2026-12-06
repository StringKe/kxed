#![cfg(all(
    feature = "mesh-iam-sql",
    feature = "livecell-fly",
    feature = "seaorm-migration",
    feature = "seaorm-sqlite",
    feature = "features",
    feature = "security"
))]

use super::support::{
    app_config, mesh_config, mesh_url, start_peer, wait_for_peers, PSK_PRIMARY,
};
use kxed::config::ConfigLoader;
use kxed::plugins::features::FeaturesPlugin;
use kxed::plugins::livecell::fly::account::Operators;
use kxed::plugins::livecell::fly::sdui::{TableQuery, Viewer};
use kxed::plugins::livecell::fly::{
    ActionTarget, ResourceContract, ResourceError, ResourceOperation,
};
use kxed::plugins::livecell::{
    CronAdmin, CronSchedulePageView, CronScheduleView, CronSchedulesResource,
};
use kxed::plugins::mesh::iam::{
    AppCtxMeshIam, AppManifest, IamAppsResource, IamRole, IamRolesResource, IamStore,
    IamUserOption, IamUserRolesResource, MemoryIamStore, MeshIamHub, PermissionSpec, RoleFilter,
    SqlIamStore, UserRoleFilter, DEFAULT_TENANT_ID,
};
use kxed::plugins::mesh::{AppCtxMesh, MeshCaller, MeshPlugin};
use kxed::plugins::seaorm::{MigrationLock, SeaOrmMigrations, SeaOrmPlugin};
use kxed::plugins::security::SecurityPlugin;
use kxed::prelude::*;
use kxed_core::testing::PluginHarness;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tempfile::tempdir;

#[derive(Clone)]
struct SharedBanner(&'static str);

#[tokio::test]
async fn p2_4_disabled_mesh_mounts_local_iam_hub_with_noop_broadcast() {
    let hub = MeshIamHub::in_memory();
    let mut harness = PluginHarness::new()
        .config_override("mesh.enabled", false)
        .plugin(MeshPlugin::new().with_iam_hub(hub))
        .boot()
        .await
        .expect("boot with mesh.enabled = false");
    let ctx = AppCtx::new(harness.app_state());
    let local_hub = ctx.iam_hub().expect("local MeshIamHub available");
    let mesh = ctx.mesh();

    let role = local_hub
        .upsert_role(
            Some(&mesh),
            IamRole::new("admin", "Admin").with_permission("billing:*"),
        )
        .await
        .expect("local upsert role succeeds");
    assert_eq!(role.version, 1);
    assert!(local_hub
        .assign_role_in_tenant(Some(&mesh), "u1", "t1", &role.id)
        .await
        .expect("local assign succeeds"));

    local_hub
        .broadcast_user_invalidation(&mesh, "u1", "password_changed")
        .await;
    local_hub
        .broadcast_user_tenant_invalidation(&mesh, "u1", "t1", "role_changed")
        .await;

    let fetched = local_hub
        .list_user_roles_in_tenant("u1", "t1")
        .await
        .unwrap();
    assert_eq!(fetched.len(), 1);
    assert_eq!(fetched[0].slug, "admin");
    assert!(local_hub
        .unassign_role_in_tenant(Some(&mesh), "u1", "t1", &role.id)
        .await
        .unwrap());
    assert_eq!(local_hub.revoke_user_all(Some(&mesh), "u1").await.unwrap(), 0);
    harness.shutdown().await.unwrap();
}

#[test]
fn p2_4_config_check_hints_when_mesh_enabled_without_trusted_proxy() {
    let cfg = ConfigLoader::testing()
        .with_override("mesh.enabled", true)
        .unwrap()
        .with_override("mesh.psk", PSK_PRIMARY)
        .unwrap();
    let report = App::new()
        .config(cfg)
        .plugin(MeshPlugin::new())
        .check_config();
    assert!(report.is_ok(), "hint must not fail config check: {report}");
    assert!(
        report
            .hints
            .iter()
            .any(|hint| hint.contains("security.trusted_proxy.policy")),
        "expected trusted_proxy hint, got: {:?}",
        report.hints
    );

    let cfg_ok = ConfigLoader::testing()
        .with_override("mesh.enabled", true)
        .unwrap()
        .with_override("mesh.psk", PSK_PRIMARY)
        .unwrap()
        .with_override("security.trusted_proxy.policy", "peer")
        .unwrap();
    let report_ok = App::new()
        .config(cfg_ok)
        .plugin(SecurityPlugin::new())
        .plugin(MeshPlugin::new())
        .check_config();
    assert!(report_ok.is_ok(), "{report_ok}");
    assert!(
        !report_ok
            .hints
            .iter()
            .any(|hint| hint.contains("mesh.enabled is true without a configured")),
        "unexpected hint when trusted_proxy is set: {:?}",
        report_ok.hints
    );
}

#[tokio::test]
async fn p1_3_mesh_call_handler_ctx_injects_app_ctx() {
    let hub_plugin = MeshPlugin::new()
        .with_config(mesh_config(PSK_PRIMARY, &[], &[], "hub-1", Vec::new()))
        .with_call_handler_ctx(
            "banner.get",
            |ctx: AppCtx, _caller: MeshCaller, _req: ()| async move {
                let banner = ctx
                    .state::<SharedBanner>()
                    .map(|b| b.0.to_owned())
                    .unwrap_or_default();
                Ok(banner)
            },
        );
    let hub_running = App::new()
        .without_logging()
        .config(app_config("hub", None))
        .provide(SharedBanner("hello-from-app-ctx"))
        .plugin(hub_plugin)
        .start()
        .await
        .expect("start hub");
    let hub_url = mesh_url(hub_running.http_addr());

    let spoke_plugin = MeshPlugin::new().with_config(mesh_config(
        PSK_PRIMARY,
        &[],
        &[],
        "spoke-1",
        vec![("hub", vec![hub_url])],
    ));
    let spoke = start_peer("spoke", spoke_plugin).await;
    wait_for_peers(spoke.app(), "hub", 1).await;

    let reply: String = spoke
        .app()
        .mesh()
        .peer("hub")
        .call("banner.get", &())
        .await
        .expect("call with AppCtx handler");
    assert_eq!(reply, "hello-from-app-ctx");

    spoke.shutdown().await;
    hub_running.shutdown().await.unwrap();
}

#[tokio::test]
async fn p1_3_iam_store_parity_and_fly_resources_crud() {
    let dir = tempdir().unwrap();
    let db_url = format!("sqlite://{}?mode=rwc", dir.path().join("iam.db").display());
    let db = kxed::plugins::seaorm::sea_orm::Database::connect(&db_url)
        .await
        .unwrap();
    SqlIamStore::migrate(&db).await.unwrap();

    let mem: Arc<dyn IamStore> = Arc::new(MemoryIamStore::new());
    let sql: Arc<dyn IamStore> = Arc::new(SqlIamStore::from_connection(db));
    for store in [&mem, &sql] {
        store
            .register_app(
                AppManifest::new("billing", "Billing", "https://billing.example/admin")
                    .with_permission(PermissionSpec::new("billing:invoices:read", "Read invoices")),
            )
            .await
            .unwrap();
        store
            .register_app(
                AppManifest::new("crm", "CRM", "https://crm.example/admin")
                    .with_permission(PermissionSpec::new("crm:leads:edit", "Edit leads")),
            )
            .await
            .unwrap();
        let admin = store
            .upsert_role(IamRole::super_admin("admin", "Super Admin"))
            .await
            .unwrap();
        let viewer = store
            .upsert_role(
                IamRole::new("viewer", "Billing Viewer").with_permission("billing:invoices:read"),
            )
            .await
            .unwrap();
        let editor = store
            .upsert_role(IamRole::new("editor", "CRM Editor").with_permission("crm:leads:edit"))
            .await
            .unwrap();
        store.assign_role("alice", "t1", &admin.id).await.unwrap();
        store.assign_role("bob", "t1", &viewer.id).await.unwrap();
        store.assign_role("bob", "t2", &editor.id).await.unwrap();
    }

    let role_mem = mem.list_roles(RoleFilter::default(), 0, 10).await.unwrap();
    let role_sql = sql.list_roles(RoleFilter::default(), 0, 10).await.unwrap();
    assert_eq!(role_mem, role_sql);
    assert_eq!(role_mem.total, 3);

    let filter = UserRoleFilter {
        tenant_id: Some("t1".to_owned()),
        ..UserRoleFilter::default()
    };
    let mem_page = mem
        .list_user_role_bindings(filter.clone(), 0, 10)
        .await
        .unwrap();
    let sql_page = sql.list_user_role_bindings(filter, 0, 10).await.unwrap();
    assert_eq!(mem_page, sql_page);
    assert_eq!(mem_page.total, 2);

    let hub = MeshIamHub::new(sql);
    let mut harness = PluginHarness::new()
        .config_override("mesh.enabled", false)
        .plugin(MeshPlugin::new().with_iam_hub(hub.clone()))
        .boot()
        .await
        .unwrap();
    let ctx = AppCtx::new(harness.app_state());
    let operators = Operators::in_tenant("t1", ["admin"]);
    let role_of = |viewer: Viewer| async move {
        Ok::<Option<String>, ResourceError>(
            (viewer.subject() == Some("alice")).then(|| "admin".to_owned()),
        )
    };
    let apps_res = IamAppsResource::new(hub.clone(), operators.clone(), role_of)
        .unwrap()
        .with_mesh(ctx.mesh());
    let roles_res =
        IamRolesResource::new(hub.clone(), ctx.mesh(), operators.clone(), role_of).unwrap();
    let user_roles_res = IamUserRolesResource::new(hub, ctx.mesh(), operators, role_of)
        .unwrap()
        .with_user_source(|_viewer| async {
            Ok(vec![
                IamUserOption::new("carol:1", "Carol (carol:1)"),
                IamUserOption::new("bob", "Bob (bob)"),
            ])
        });

    let zh = kxed::plugins::livecell::Language::parse("zh-CN").unwrap();
    assert!(IamAppsResource::icon().is_some() && IamRolesResource::icon().is_some() && IamUserRolesResource::icon().is_some());
    assert_eq!(IamAppsResource::localized_plural_label(&zh), "应用清单");
    assert_eq!(IamRolesResource::localized_plural_label(&zh), "角色管理");
    assert_eq!(IamUserRolesResource::localized_plural_label(&zh), "用户角色分配");

    let op = Viewer::authenticated("alice").with_tenant("t1");
    let guest = Viewer::authenticated("guest").with_tenant("t1");
    let op_access = apps_res.access(&op, None).await.unwrap();
    assert!(op_access.allows(ResourceOperation::List) && op_access.allows(ResourceOperation::Update));
    assert!(!apps_res.access(&guest, None).await.unwrap().allows(ResourceOperation::List));
    assert_eq!(apps_res.list(&op, &TableQuery::new()).await.unwrap().records().len(), 2);

    let billing_id = "billing".to_owned();
    apps_res
        .update(&op, &billing_id, &json!({
            "display_name": "Billing Hub", "category": "增长核心", "parent": "MiniApp 裂变站",
            "sort_order": 42, "icon": "layers", "description": "账单与分润"
        }))
        .await
        .unwrap();
    let updated = apps_res.find(&op, &billing_id).await.unwrap();
    assert_eq!(updated["display_name"], "Billing Hub");
    assert_eq!(updated["category"], "增长核心");
    assert_eq!(updated["parent"], "MiniApp 裂变站");
    assert_eq!(updated["sort_order"], 42);
    assert_eq!(updated["icon"], "layers");

    apps_res
        .update(&op, &billing_id, &json!({ "category": "", "parent": "", "sort_order": "" }))
        .await
        .unwrap();
    let cleared = apps_res.find(&op, &billing_id).await.unwrap();
    assert_eq!(cleared["category"], "");
    assert_eq!(cleared["parent"], "");
    assert_eq!(cleared["sort_order"], 0);

    let mounted_role_form = roles_res
        .mount_form(&op, kxed::plugins::livecell::MountReason::Initial, json!({ "permissions": [] }))
        .await
        .unwrap();
    let base_ctx = kxed::plugins::livecell::sdui::ClosureCtx::empty();
    let role_ctx = base_ctx.for_record(&mounted_role_form);
    let role_html = IamRolesResource::form().render(&role_ctx).into_string();
    assert!(role_html.contains("Billing Hub (billing)") && role_html.contains("CRM (crm)"), "{role_html}");
    assert!(role_html.contains("data-kxed-bulk-toggle=\"permissions\"") && role_html.contains("$set("), "{role_html}");
    assert!(role_html.contains("x-model=\"search\""), "{role_html}");

    let ops_role_id = roles_res
        .create(&op, &json!({
            "slug": "cross_ops", "name": "跨应用运营",
            "permissions": ["billing:invoices:read", "crm:leads:edit"]
        }))
        .await
        .unwrap();
    assert_eq!(roles_res.find(&op, &ops_role_id).await.unwrap()["permissions_count"], 2);

    let empty_table_state = kxed::plugins::livecell::sdui::TableState::new(
        "iam-user-roles",
        Arc::new(kxed::plugins::livecell::sdui::MemoryRecords::new([])),
    );
    let empty_table_html = user_roles_res.table_for(&empty_table_state).render().into_string();
    assert!(!empty_table_html.contains("tenant_id"), "{empty_table_html}");

    let mounted_assign_form = user_roles_res
        .mount_form(&op, kxed::plugins::livecell::MountReason::Initial, user_roles_res.blank_form())
        .await
        .unwrap();
    let assign_ctx = base_ctx.for_record(&mounted_assign_form);
    let assign_form_html = user_roles_res.create_form().render(&assign_ctx).into_string();
    assert!(assign_form_html.contains("Carol (carol:1)"), "{assign_form_html}");
    assert!(!assign_form_html.contains("name=\"tenant_id\""), "{assign_form_html}");

    let created_id = user_roles_res
        .create(&op, &json!({ "user_id": "carol:1", "role_ids": ["viewer", ops_role_id] }))
        .await
        .unwrap();
    let found = user_roles_res.find(&op, &created_id).await.unwrap();
    assert_eq!(found["user_id"], "carol:1");
    assert_eq!(found["user_label"], "Carol (carol:1)");
    assert_eq!(found["tenant_id"], DEFAULT_TENANT_ID);
    assert_eq!(found["roles_count"], 2);

    user_roles_res.update(&op, &created_id, &json!({ "role_ids": [] })).await.unwrap();
    assert!(user_roles_res.find(&op, &created_id).await.is_err());
    harness.shutdown().await.unwrap();
}

#[tokio::test]
async fn p1_4_seaorm_auto_migrate_aggregates_registered_plugin_migrations() {
    let dir = tempdir().unwrap();
    let db_url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("auto_migrate.db").display()
    );
    let lock = MigrationLock::new("test-auto-migrate-p1-4");
    let mut harness = PluginHarness::new()
        .config_override("database.url", db_url)
        .config_override("mesh.enabled", false)
        .plugin(SeaOrmPlugin::new().with_auto_migrate(lock))
        .plugin(FeaturesPlugin::new().with_audit_log())
        .plugin(MeshPlugin::new().with_iam_hub_sql())
        .boot()
        .await
        .expect("empty sqlite DB boots cleanly via with_auto_migrate without manual Migrator");

    let migrations = harness
        .require_state::<SeaOrmMigrations>()
        .expect("SeaOrmMigrations published");
    let states = migrations.status().await.unwrap();
    assert!(states.iter().all(|s| s.applied), "all applied: {states:?}");
    assert!(states.iter().any(|s| s.name.contains("audit_log")));
    assert!(states.iter().any(|s| s.name.contains("mesh_iam")));
    assert!(states.iter().any(|s| s.name.contains("features")));
    harness.shutdown().await.unwrap();
}

struct FakeCronAdmin {
    triggers: Arc<AtomicUsize>,
}

impl CronAdmin for FakeCronAdmin {
    fn schedules<'a>(
        &'a self,
        _task: Option<&'a str>,
        _after: Option<&'a str>,
        _limit: usize,
    ) -> kxed::plugins::livecell::ComponentFuture<'a, Result<CronSchedulePageView, ResourceError>>
    {
        Box::pin(async move {
            Ok(CronSchedulePageView {
                rows: vec![CronScheduleView {
                    id: "cron-1".to_owned(),
                    name: "nightly_cleanup".to_owned(),
                    task: "cleanup".to_owned(),
                    expression: "0 0 3 * * *".to_owned(),
                    misfire: "default".to_owned(),
                    overlap: "default".to_owned(),
                    declared: true,
                    next_fire_at: None,
                }],
                next: None,
            })
        })
    }

    fn trigger<'a>(
        &'a self,
        _id: &'a str,
    ) -> kxed::plugins::livecell::ComponentFuture<'a, Result<String, ResourceError>> {
        Box::pin(async move {
            self.triggers.fetch_add(1, Ordering::SeqCst);
            Ok("task-triggered-1".to_owned())
        })
    }
}

#[tokio::test]
async fn p1_7_cron_schedules_resource_lists_and_triggers_for_operators() {
    let triggers = Arc::new(AtomicUsize::new(0));
    let admin: Arc<dyn CronAdmin> = Arc::new(FakeCronAdmin {
        triggers: triggers.clone(),
    });
    let operators = Operators::in_tenant("t1", ["admin"]);
    let role_of = |viewer: Viewer| async move {
        Ok::<Option<String>, ResourceError>(
            (viewer.subject() == Some("alice")).then(|| "admin".to_owned()),
        )
    };
    let resource = CronSchedulesResource::new(admin, operators, role_of).unwrap();
    let op = Viewer::authenticated("alice").with_tenant("t1");
    let guest = Viewer::authenticated("bob").with_tenant("t1");
    assert_eq!(resource.list(&op, &TableQuery::new()).await.unwrap().records().len(), 1);
    assert!(resource.list(&guest, &TableQuery::new()).await.is_err());
    resource
        .run_action(&op, "trigger", &ActionTarget::Record("cron-1".to_owned()), &Value::Null)
        .await
        .unwrap();
    assert_eq!(triggers.load(Ordering::SeqCst), 1);
}
