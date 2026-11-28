//! `migrate down` 的失败结局：没有 migrator 时 `check` 在确认提示之前拒绝，没有实现 `down` 的迁移按名字报出。

use super::{
    boot, call, database_url, down, registration, state, status, tables, up, Create, NOTES, TAGS,
};
use kxed_core::command::ParsedArgs;
use kxed_core::{AppCtx, StatusCode};
use kxed_plugins::seaorm::sea_orm::{ConnectionTrait, DbErr};
use kxed_plugins::seaorm::sea_orm_migration::async_trait::async_trait;
use kxed_plugins::seaorm::sea_orm_migration::{
    MigrationName, MigrationTrait, MigratorTrait, SchemaManager,
};
use kxed_plugins::seaorm::{MigrationLock, SeaOrmPlugin};

/// 只实现 `up`：`down` 走 sea-orm-migration 的缺省实现。
struct OneWay(&'static str, &'static str);

impl MigrationName for OneWay {
    fn name(&self) -> &str {
        self.0
    }
}

#[async_trait]
impl MigrationTrait for OneWay {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let sql = format!("CREATE TABLE {} (id INTEGER NOT NULL PRIMARY KEY)", self.1);
        manager
            .get_connection()
            .execute_unprepared(&sql)
            .await
            .map(drop)
    }
}

/// 最近执行的 `tags` 可以回滚，更早的 `notes` 不可以。
pub(crate) struct OldestOneWay;

#[async_trait]
impl MigratorTrait for OldestOneWay {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(OneWay(NOTES, "notes")),
            Box::new(Create(TAGS, "tags")),
        ]
    }
}

#[tokio::test]
async fn a_migration_without_down_is_named_and_the_run_is_undone() {
    let directory = tempfile::tempdir().unwrap();
    let plugin =
        SeaOrmPlugin::new().migrate::<OldestOneWay>(MigrationLock::new("kxed.seaorm.command"));
    let mut manager = boot(&database_url(&directory), plugin, true).await;
    up(&manager, &[]).await;

    let error = call(&manager, &["migrate", "down"], &[("steps", "2")])
        .await
        .unwrap_err();
    assert_eq!(error.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(error.code(), Some("migration_no_down"));
    let message = error.to_string();
    assert!(message.contains(NOTES), "{message}");
    assert!(message.contains("has no down()"), "{message}");
    // SQLite 的 DDL 随迁移事务撤回：排在前面的 `tags` 没有留在已回滚状态。
    assert_eq!(
        status(&manager).await,
        vec![state(NOTES, "applied"), state(TAGS, "applied")]
    );
    assert_eq!(tables(&manager, "tags").await, 1);

    // 只回滚实现了 `down` 的那一个照常成功。
    assert_eq!(down(&manager, "1").await, vec![vec![TAGS.to_owned()]]);
    assert_eq!(tables(&manager, "tags").await, 0);
    manager.shutdown().await.unwrap();
}

/// 破坏性命令的确认提示排在 `check` 之后：没有 migrator 的应用在提示之前就得到注册方法。
#[tokio::test]
async fn down_without_a_migrator_fails_its_check() {
    let directory = tempfile::tempdir().unwrap();
    let mut manager = boot(&database_url(&directory), SeaOrmPlugin::new(), true).await;
    let mut parsed = ParsedArgs::new();
    parsed.push("steps", "1");
    let registration = registration(&["migrate", "down"]);
    let command = (registration.parse)(&parsed).expect("arguments parse");
    let ctx = AppCtx::new(manager.app_state());
    let error = (registration.check)(&*command, &ctx).await.unwrap_err();
    assert_eq!(error.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(error.code(), Some("migration_not_registered"));
    let message = error.to_string();
    assert!(
        message.contains("SeaOrmPlugin has no migrator"),
        "{message}"
    );
    manager.shutdown().await.unwrap();
}
