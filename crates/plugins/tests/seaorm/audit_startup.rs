//! 审计实体的 id 类型族与 `audit.actor_id_type` 不一致时，预检与 `SeaOrmPlugin::start` 在连库之前 fail-closed。
#![cfg(feature = "seaorm-sqlite")]

use kxed_core::plugin::{Plugin, PluginError, PluginManager, PluginPhase, ProcessLocalProbe};
use kxed_core::{ConfigLoader, ConfigRepository};
use kxed_plugins::seaorm::sea_orm::EntityName;
use kxed_plugins::seaorm::SeaOrmPlugin;

mod invoice {
    use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[kxed_plugins::seaorm::audit(id = Uuid)]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "kxed_audit_invoices")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
}

fn repository(url: &str, actor_id_type: Option<&str>) -> ConfigRepository {
    let loader = ConfigLoader::testing()
        .with_override("database.url", url)
        .unwrap();
    let loader = match actor_id_type {
        Some(actor_id_type) => loader
            .with_override("audit.actor_id_type", actor_id_type)
            .unwrap(),
        None => loader,
    };
    loader.load().unwrap()
}

async fn boot(repository: ConfigRepository) -> Result<PluginManager, PluginError> {
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository).unwrap();
    manager.register(SeaOrmPlugin::new()).unwrap();
    manager.boot().await?;
    Ok(manager)
}

#[tokio::test]
async fn mismatched_entities_fail_before_the_database_connects() {
    let root = tempfile::tempdir().unwrap();
    let url = format!("sqlite:{}", root.path().join("missing/app.db").display());
    for actor_id_type in [None, Some("varchar")] {
        let error = boot(repository(&url, actor_id_type))
            .await
            .err()
            .expect("start must fail closed");
        let message = error.to_string();
        assert!(
            matches!(
                error,
                PluginError::Lifecycle {
                    phase: PluginPhase::Build,
                    ..
                }
            ),
            "{message}"
        );
        assert!(error.is_configuration(), "{message}");
        let table = invoice::Entity.table_name();
        assert!(
            message.contains(&format!("{table} (id = Uuid)")),
            "{message}"
        );
        assert!(!message.contains("database connection failed"), "{message}");
    }
}

#[test]
fn the_config_check_rejects_what_start_rejects() {
    let url = "sqlite::memory:";
    let check = |actor_id_type| {
        let probe = ProcessLocalProbe::new(repository(url, actor_id_type), Vec::new());
        <SeaOrmPlugin as Plugin>::check_type_config(&probe)
    };
    let table = invoice::Entity.table_name();
    for actor_id_type in [None, Some("varchar")] {
        let message = check(actor_id_type)
            .expect_err("the config check must reject mismatched entities")
            .to_string();
        assert!(
            message.contains(&format!("{table} (id = Uuid)")),
            "{message}"
        );
    }
    check(Some("uuid")).unwrap();
}

#[tokio::test]
async fn matching_entities_start_the_database() {
    let root = tempfile::tempdir().unwrap();
    let url = format!("sqlite:{}?mode=rwc", root.path().join("app.db").display());
    let mut manager = boot(repository(&url, Some("uuid"))).await.unwrap();
    manager.shutdown().await.unwrap();
}
