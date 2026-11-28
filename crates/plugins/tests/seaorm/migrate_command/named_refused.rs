//! 具名连接上登记或指向错误时的结局：命令在碰数据之前拒绝，启动失败并带上连接名。

use super::named::{analytics_url, boot, plugin, run, try_boot, VisitSeeder, ON};
use super::{database_url, Create, Migrator, NOTES, TAGS};
use kxed_core::StatusCode;
use kxed_plugins::seaorm::sea_orm_migration::async_trait::async_trait;
use kxed_plugins::seaorm::sea_orm_migration::{MigrationTrait, MigratorTrait};
use kxed_plugins::seaorm::{MigrationLock, SeaOrmPlugin, DATABASE_CONNECTION_MISSING};

/// 第二条迁移建同名的表，必然失败。
struct Failing;

#[async_trait]
impl MigratorTrait for Failing {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(Create(NOTES, "notes")),
            Box::new(Create(TAGS, "notes")),
        ]
    }
}

/// 名字拼错、没有登记、库只在进程内，都在碰数据之前拒绝，状态码与 code 区分开。
#[tokio::test]
async fn a_connection_that_cannot_be_targeted_is_refused_before_touching_data() {
    let directory = tempfile::tempdir().unwrap();
    let mut manager = boot(&directory, plugin(), true).await;
    let commands = [
        ["migrate", "status"],
        ["migrate", "up"],
        ["migrate", "down"],
        ["db", "seed"],
    ];
    for path in commands {
        let steps: &[(&str, &str)] = if path == ["migrate", "down"] {
            &[("steps", "1")]
        } else {
            &[]
        };
        let with = |name: &'static str| [steps, &[("connection", name)]].concat();
        let typo = with("analytic");
        let error = run(&manager, &path, &typo, false).await.unwrap_err();
        assert_eq!(error.status(), StatusCode::UNPROCESSABLE_ENTITY, "{path:?}");
        assert_eq!(error.code(), Some(DATABASE_CONNECTION_MISSING), "{path:?}");
        let message = error.to_string();
        assert!(message.contains("analytics, reports"), "{message}");

        let memory = with("reports");
        let error = run(&manager, &path, &memory, false).await.unwrap_err();
        assert_eq!(error.status(), StatusCode::SERVICE_UNAVAILABLE, "{path:?}");
        assert!(
            error.to_string().contains("process-local"),
            "{path:?}: {error}"
        );
    }
    manager.shutdown().await.unwrap();

    let directory = tempfile::tempdir().unwrap();
    let mut manager = boot(&directory, SeaOrmPlugin::new(), true).await;
    for (path, code) in [
        (["migrate", "up"], "migration_not_registered"),
        (["db", "seed"], "seeder_not_registered"),
    ] {
        let error = run(&manager, &path, &ON, false).await.unwrap_err();
        assert_eq!(error.status(), StatusCode::UNPROCESSABLE_ENTITY, "{path:?}");
        assert_eq!(error.code(), Some(code), "{path:?}");
        assert!(
            error.to_string().contains("`analytics`"),
            "{path:?}: {error}"
        );
    }
    manager.shutdown().await.unwrap();
}

/// 登记了迁移的名字不在 `database.connections` 里时启动失败，没有任何连接被留下。
#[tokio::test]
async fn registering_an_unconfigured_connection_fails_startup() {
    let directory = tempfile::tempdir().unwrap();
    let plugin = SeaOrmPlugin::new()
        .migrate_of::<Migrator>("typo", MigrationLock::new("kxed.seaorm.named"))
        .seed_of::<VisitSeeder>("also_typo");
    let (primary, analytics) = (database_url(&directory), analytics_url(&directory));
    let Err(error) = try_boot(&primary, &analytics, plugin, false).await else {
        panic!("startup accepted a migrator for an unconfigured connection");
    };
    let message = error.to_string();
    assert!(message.contains("named database `typo`"), "{message}");
    assert!(message.contains("database.connections"), "{message}");
}

/// 具名库的迁移失败即启动失败，主库的连接随之关闭，错误点名是哪个连接。
#[tokio::test]
async fn a_failing_named_migration_fails_startup() {
    let directory = tempfile::tempdir().unwrap();
    let lock = MigrationLock::new("kxed.seaorm.named");
    let plugin = SeaOrmPlugin::new().migrate_of::<Failing>("analytics", lock);
    let (primary, analytics) = (database_url(&directory), analytics_url(&directory));
    let Err(error) = try_boot(&primary, &analytics, plugin, false).await else {
        panic!("startup accepted a failing named migration");
    };
    let message = error.to_string();
    assert!(
        message.contains("named database `analytics` migration failed"),
        "{message}"
    );
}
