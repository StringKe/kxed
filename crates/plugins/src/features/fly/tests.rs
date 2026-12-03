use super::render::{messages, SOURCES};
use super::FeaturesPage;
use kxed_core::plugin::AppState;
use kxed_core::AppCtx;
use kxed_livecell::fly::account::Operators;
use kxed_livecell::fly::sdui::Viewer;
use kxed_livecell::fly::ResourceError;

async fn allow_none(_: Viewer) -> Result<Option<String>, ResourceError> {
    Ok(None)
}

#[test]
fn empty_operator_roles_are_rejected() {
    let app = AppCtx::new(AppState::default());
    let err = FeaturesPage::new(app, Operators::new("ops", Vec::<String>::new()), allow_none);
    assert!(err.is_err());
}

#[test]
fn all_locales_parse_and_share_english_keys() {
    let _ = messages();
    let en = SOURCES.iter().find(|(lang, _)| *lang == "en").unwrap().1;
    let keys: Vec<&str> = en
        .lines()
        .filter_map(|line| line.split_once(" = ").map(|(k, _)| k.trim()))
        .filter(|key| !key.is_empty())
        .collect();
    for (lang, content) in SOURCES {
        for key in &keys {
            assert!(
                content.contains(&format!("{key} =")),
                "locale {lang} missing key {key}"
            );
        }
    }
}

#[cfg(feature = "seaorm-sqlite")]
mod integration {
    use super::super::{
        FeaturesPage, GLOBAL_DISABLE, GLOBAL_ENABLE, GLOBAL_RESET, SCOPE_RESET, SCOPE_SAVE,
    };
    use crate::features::{AppCtxFeatures, FeatureRollout, FeaturesPlugin, FEATURES_TABLE};
    use crate::seaorm::sea_orm::DatabaseConnection;
    use crate::seaorm::sea_orm_migration::{MigrationTrait, MigratorTrait};
    use crate::seaorm::{audit, MigrationLock, SeaOrmPlugin};
    use kxed_core::testing::PluginHarness;
    use kxed_livecell::fly::account::Operators;
    use kxed_livecell::fly::sdui::{LiveErrorKind, LivecellRuntime, MountError, Viewer};
    use kxed_livecell::fly::{ResourceError, ResourceErrorKind};
    use kxed_livecell::{
        ClientKind, ClientMessage, ComponentCall, ComponentUpdate, MountedPage, PROTOCOL_VERSION,
    };
    use serde_json::{json, Value};

    struct Migrator;

    #[async_trait::async_trait]
    impl MigratorTrait for Migrator {
        fn migrations() -> Vec<Box<dyn MigrationTrait>> {
            let mut list = audit::history_migrations();
            list.extend(FeaturesPlugin::migrations());
            list
        }
    }

    async fn setup() -> (kxed_core::testing::RunningPluginHarness, DatabaseConnection) {
        let harness = PluginHarness::new()
            .config_override("database.url", "sqlite::memory:")
            .config_override("database.max_connections", 1)
            .plugin(
                SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("test_features_fly")),
            )
            .plugin(
                FeaturesPlugin::new()
                    .with_feature("billing-v2", FeatureRollout::percent(10))
                    .with_feature("dark-mode", FeatureRollout::none())
                    .with_audit_log(),
            );
        let running = harness.boot().await.unwrap();
        let db = (*running.app().state::<DatabaseConnection>().unwrap()).clone();
        (running, db)
    }

    fn viewer(subject: &str, tenant: &str) -> Viewer {
        Viewer::authenticated(subject)
            .with_guard("web")
            .with_tenant(tenant)
    }

    async fn role_of(viewer: Viewer) -> Result<Option<String>, ResourceError> {
        match viewer.subject() {
            Some("1") => Ok(Some("operator".to_owned())),
            Some("2") => Ok(Some("member".to_owned())),
            _ => Err(ResourceError::operation(ResourceErrorKind::Failed)),
        }
    }

    async fn send_commit(
        runtime: &LivecellRuntime,
        mounted: &MountedPage,
        revision: &mut u64,
        viewer: &Viewer,
        updates: Vec<ComponentUpdate>,
        calls: Vec<ComponentCall>,
    ) {
        let target = calls
            .first()
            .map(|call| call.method.clone())
            .unwrap_or_default();
        let message = ClientMessage {
            version: PROTOCOL_VERSION,
            connection: mounted.connection.clone(),
            page: mounted.page.clone(),
            guard: mounted.guard.clone(),
            csrf: mounted.csrf.clone(),
            revision: *revision,
            event_id: format!("ev-{}", *revision),
            kind: ClientKind::Event,
            target,
            payload: Value::Object(serde_json::Map::new()),
            updates,
            calls,
        };
        let response = runtime.handle(message, viewer).await.unwrap();
        *revision = response.revision;
    }

    fn call(method: &str, params: Vec<Value>) -> ComponentCall {
        ComponentCall {
            method: method.to_owned(),
            params,
            metadata: Value::Null,
        }
    }

    #[tokio::test]
    async fn non_operators_are_denied_and_operators_can_toggle_and_audit() {
        let (mut running, db) = setup().await;
        let page = FeaturesPage::new(
            running.app().clone(),
            Operators::new("ops", ["operator"]),
            role_of,
        )
        .unwrap();

        assert!(!page.allows(viewer("2", "ops")).await.unwrap());
        assert!(!page.allows(viewer("1", "acme")).await.unwrap());
        assert!(page.allows(viewer("1", "ops")).await.unwrap());

        let runtime = LivecellRuntime::default();
        runtime.page("/ops/features", move || page.clone()).unwrap();

        let denied = runtime
            .mount("/ops/features", None, viewer("2", "ops"))
            .await;
        assert!(matches!(
            denied,
            Err(MountError::Component(error)) if error.kind() == LiveErrorKind::Forbidden
        ));

        let operator = viewer("1", "ops");
        let mounted = runtime
            .mount("/ops/features", None, operator.clone())
            .await
            .unwrap();
        let html = mounted.html.__rendered();
        assert!(html.contains("billing-v2"), "{html}");
        assert!(html.contains("dark-mode"), "{html}");
        assert!(html.contains("10%"), "{html}");

        let mut revision = mounted.revision;
        // 全局强制开启 dark-mode
        send_commit(
            &runtime,
            &mounted,
            &mut revision,
            &operator,
            Vec::new(),
            vec![call(GLOBAL_ENABLE, vec![json!("dark-mode")])],
        )
        .await;
        let features = running.app().features().unwrap();
        assert!(features.is_active("dark-mode", "user:9").await.unwrap());

        // 全局强制关闭
        send_commit(
            &runtime,
            &mounted,
            &mut revision,
            &operator,
            Vec::new(),
            vec![call(GLOBAL_DISABLE, vec![json!("dark-mode")])],
        )
        .await;
        assert!(!features.is_active("dark-mode", "user:9").await.unwrap());

        // 按范围覆写 tenant:acme 开启
        send_commit(
            &runtime,
            &mounted,
            &mut revision,
            &operator,
            vec![
                ComponentUpdate {
                    path: "field:feature".to_owned(),
                    value: json!("dark-mode"),
                },
                ComponentUpdate {
                    path: "field:scope".to_owned(),
                    value: json!("tenant:acme"),
                },
                ComponentUpdate {
                    path: "field:active".to_owned(),
                    value: json!(true),
                },
            ],
            vec![call(SCOPE_SAVE, vec![])],
        )
        .await;
        assert!(features
            .is_active("dark-mode", "tenant:acme")
            .await
            .unwrap());
        assert!(!features
            .is_active("dark-mode", "tenant:other")
            .await
            .unwrap());

        // 清除范围覆写与全局覆写
        send_commit(
            &runtime,
            &mounted,
            &mut revision,
            &operator,
            Vec::new(),
            vec![
                call(SCOPE_RESET, vec![json!("dark-mode"), json!("tenant:acme")]),
                call(GLOBAL_RESET, vec![json!("dark-mode")]),
            ],
        )
        .await;
        assert!(!features
            .is_active("dark-mode", "tenant:acme")
            .await
            .unwrap());

        // 验证联动 FeaturesPlugin::with_audit_log() 写入了带操作者的审计记录
        let logs = audit::records(&db, FEATURES_TABLE).await.unwrap();
        assert_eq!(logs.len(), 5, "{logs:?}");
        assert!(logs.iter().all(|row| row.actor_id.as_deref() == Some("1")));
        assert!(logs.iter().any(|row| row.action == "enable"));
        assert!(logs.iter().any(|row| row.action == "disable"));
        assert!(logs.iter().any(|row| row.action == "reset"));

        running.shutdown().await.unwrap();
    }
}
