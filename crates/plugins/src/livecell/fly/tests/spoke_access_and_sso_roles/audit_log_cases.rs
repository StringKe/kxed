use super::test_spoke_sso;
use crate::livecell::fly::tests::sso::b64_key;
use crate::livecell::{FlyAccountPlugin, Tenancy};
use kxed_core::ConfigLoader;
use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_livecell::fly::ops::AuditLogSource;
use std::sync::Arc;

#[tokio::test]
async fn stateless_spoke_without_seaorm_boots_with_zero_process_local_surfaces() {
    let sso = test_spoke_sso(91);
    let fly = FlyAccountPlugin::stateless_spoke("/account", "/admin")
        .unwrap()
        .with_tenancy(Tenancy::Single)
        .with_sso(sso);

    let config = ConfigLoader::testing()
        .with_override("app.slug", "spoke_zero_db")
        .unwrap()
        .with_override("app.key", b64_key(92).as_str())
        .unwrap()
        .with_override("session.cookie.secure", false)
        .unwrap()
        .load()
        .unwrap();
    let probe = ProcessLocalProbe::new(config, Vec::new());
    let surfaces = fly.process_local_surfaces(&probe).unwrap();
    assert!(
        surfaces.is_empty(),
        "stateless_spoke without SeaOrmPlugin must have zero ProcessLocalSurface: {surfaces:?}"
    );

    let mut running = PluginHarness::new()
        .config_override("app.slug", "spoke_zero_db")
        .config_override("app.key", b64_key(92).as_str())
        .config_override("session.cookie.secure", false)
        .plugin(fly)
        .boot()
        .await
        .unwrap();

    assert!(running.state::<Arc<dyn AuditLogSource>>().is_none());
    running.shutdown().await.unwrap();
}

#[cfg(all(feature = "livecell-fly-seaorm", feature = "seaorm-sqlite"))]
#[tokio::test]
async fn stateless_spoke_with_seaorm_auto_installs_audit_log_source_and_serves_ops_list() {
    use crate::livecell::procedures::ops::audit_log;
    use crate::seaorm::SeaOrmPlugin;
    use crate::seaorm::audit::history::AuditLogStore;
    use crate::seaorm::audit::{self, Actor, within_actor};
    use crate::seaorm::sea_orm::DatabaseConnection;
    use crate::seaorm::sea_orm_migration::SchemaManager;
    use kxed_core::auth::{
        Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture, FilterPlan, FilterRequest,
    };
    use kxed_core::{AppCtx, GuardName, Identity, RequestContext};
    use kxed_runtime::procedure::{AppCtxProcedures, ListInput};
    use serde_json::json;
    use std::sync::atomic::{AtomicBool, Ordering};

    struct AllowAllOps;

    impl Authorizer for AllowAllOps {
        fn inspect<'a>(
            &'a self,
            _request: &'a AuthzRequest,
        ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
            Box::pin(async { Ok(AuthzDecision::allow(vec!["allow_all".into()], 1)) })
        }

        fn plan_filter<'a>(
            &'a self,
            _request: &'a FilterRequest,
        ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
            Box::pin(async { Ok(FilterPlan::AllowAll) })
        }
    }

    let seen_in_panels = Arc::new(AtomicBool::new(false));
    let seen_flag = Arc::clone(&seen_in_panels);
    let sso = test_spoke_sso(93);
    // 刻意先注册 stateless_spoke 再注册 SeaOrmPlugin，验证 declaration.after::<SeaOrmPlugin>() 保证启动顺序。
    let fly = FlyAccountPlugin::stateless_spoke("/account", "/admin")
        .unwrap()
        .with_tenancy(Tenancy::Single)
        .with_sso(sso)
        .with_authorizer(Arc::new(AllowAllOps))
        .with_panels_ctx(move |_accounts, ctx| {
            seen_flag.store(
                ctx.state::<Arc<dyn AuditLogSource>>().is_some(),
                Ordering::SeqCst,
            );
            Ok(())
        });

    let mut running = PluginHarness::new()
        .config_override("app.slug", "spoke_audit_db")
        .config_override("app.key", b64_key(94).as_str())
        .config_override("session.cookie.secure", false)
        .config_override("database.url", "sqlite::memory:")
        .plugin(fly)
        .plugin(SeaOrmPlugin::new())
        .boot()
        .await
        .unwrap();

    assert!(
        seen_in_panels.load(Ordering::SeqCst),
        "AuditLogSource must be registered before with_panels_ctx runs"
    );
    assert!(running.state::<Arc<dyn AuditLogSource>>().is_some());
    assert!(running.state::<Arc<dyn AuditLogStore>>().is_some());

    let db = (*running.state::<DatabaseConnection>().unwrap()).clone();
    let manager = SchemaManager::new(&db);
    for migration in audit::history_migrations() {
        migration.up(&manager).await.unwrap();
    }

    let request = RequestContext::new("request", running.app_state());
    let identity = Identity::new(GuardName::new("user").unwrap(), "ops-1", "session").unwrap();
    request.set_identity(Arc::new(identity)).unwrap();
    let ctx = AppCtx::with_request(request);

    // 空表时返回空页，而不是 "the audit log source is not registered"。
    let empty = ctx
        .call(audit_log::list, ListInput::default())
        .await
        .expect("empty audit table must return empty page");
    assert_eq!(empty.data.len(), 0);

    let actor = Actor::new("user", "42").unwrap();
    within_actor(actor, async {
        audit::record(&db, "orders", "approve", json!({"order_id": 1001}))
            .await
            .unwrap();
    })
    .await;

    let populated = ctx
        .call(audit_log::list, ListInput::default())
        .await
        .expect("populated audit table must return real rows");
    assert_eq!(populated.data.len(), 1);
    let row = serde_json::to_value(&populated.data[0]).unwrap();
    assert_eq!(row["entity"], json!("orders"));
    assert_eq!(row["action"], json!("approve"));
    assert_eq!(row["actor"], json!("user:42"));

    running.shutdown().await.unwrap();
}
