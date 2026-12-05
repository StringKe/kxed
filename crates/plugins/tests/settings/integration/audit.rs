//! `with_audit_log()`：每次保存在同一事务里写一条 `kxed_settings` 业务记录，只记字段名；冲突不留记录，缺审计表时服务进程启动失败。

use crate::support::{audited, serving, sqlite, Billing};
use kxed_core::testing::PluginHarness;
use kxed_plugins::seaorm::audit;
use kxed_plugins::seaorm::sea_orm::sea_query::{Alias, DynIden, IntoIden};
use kxed_plugins::seaorm::sea_orm::DatabaseConnection;
use kxed_plugins::seaorm::sea_orm_migration::async_trait::async_trait;
use kxed_plugins::seaorm::sea_orm_migration::{MigrationTrait, MigratorTrait};
use kxed_plugins::seaorm::{MigrationLock, SeaOrmPlugin};
use kxed_plugins::settings::{AppCtxSettings, SettingsPlugin};
use serde_json::json;

#[tokio::test]
async fn each_save_writes_one_record_with_the_changed_field_names() {
    let db = sqlite();
    let mut running = audited(&db.url).boot().await.unwrap();
    let app = running.app().clone();
    let secret = Billing {
        invoice_prefix: "SECRET-PREFIX".to_owned(),
        ..Billing::default()
    };
    assert_eq!(app.save_settings(&secret, 0).await.unwrap(), 1);
    let stale = app.save_settings(&Billing::default(), 0).await.unwrap_err();
    assert_eq!(stale.code(), Some("settings_version_conflict"));
    let longer = Billing {
        trial_days: 30,
        ..secret
    };
    assert_eq!(app.save_settings(&longer, 1).await.unwrap(), 2);

    let connection = running.require_state::<DatabaseConnection>().unwrap();
    let records = audit::records(&*connection, "kxed_settings").await.unwrap();
    let changes: Vec<_> = records.iter().map(|entry| entry.changes.clone()).collect();
    assert_eq!(
        changes,
        [
            json!({"group": "billing", "version": 2, "fields": ["trial_days"]}),
            json!({"group": "billing", "version": 1, "fields": ["discount", "enabled", "invoice_prefix", "plans", "trial_days"]}),
        ]
    );
    assert!(records.iter().all(|entry| entry.action == "save"));
    assert!(!format!("{changes:?}").contains("SECRET-PREFIX"));
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn without_the_switch_saves_write_no_record() {
    let db = sqlite();
    let mut running = serving(&db.url).boot().await.unwrap();
    running
        .app()
        .save_settings(&Billing::default(), 0)
        .await
        .unwrap();
    let connection = running.require_state::<DatabaseConnection>().unwrap();
    let records = audit::records(&*connection, "kxed_settings").await.unwrap();
    assert!(records.is_empty(), "{records:?}");
    running.shutdown().await.unwrap();
}

struct WithoutAuditLog;

#[async_trait]
impl MigratorTrait for WithoutAuditLog {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        SettingsPlugin::migrations()
    }

    fn migration_table_name() -> DynIden {
        Alias::new("kxed_settings_bare_test_migrations").into_iden()
    }
}

#[tokio::test]
async fn a_missing_audit_table_fails_the_start() {
    let db = sqlite();
    let lock = MigrationLock::new("kxed-settings-bare-tests");
    let booted = PluginHarness::new()
        .config_override("database.url", &db.url)
        .plugin(
            SeaOrmPlugin::new()
                .migrate::<WithoutAuditLog>(lock)
                .without_plugin_migrations(),
        )
        .plugin(SettingsPlugin::new().with_audit_log())
        .boot()
        .await;
    let error = booted.err().expect("the start fails").to_string();
    assert!(error.contains("audit::history_migrations()"), "{error}");
}
