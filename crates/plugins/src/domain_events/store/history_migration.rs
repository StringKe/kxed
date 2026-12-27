use super::schema::{ensure_missing, specs};
use crate::domain_events::tables::DomainEventTables;
use crate::seaorm::sea_orm::{ConnectionTrait, DbBackend, DbErr};
use crate::seaorm::sea_orm_migration::async_trait::async_trait;
use crate::seaorm::sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};
use crate::seaorm::sql::indexes;

/// 存量 Outbox 大表的在线历史索引补齐迁移：TiDB 上 `ALTER TABLE ... ADD INDEX` 原生在线异步执行不锁表。
pub(crate) struct DomainEventsHistoryIndexMigration {
    migration_name: String,
    tables: DomainEventTables,
}

impl DomainEventsHistoryIndexMigration {
    pub(crate) fn new(tables: DomainEventTables) -> Self {
        let migration_name = if tables == DomainEventTables::default() {
            "m20261216_000001_kxed_domain_events_history_index".to_owned()
        } else {
            format!("m20261216_000001_{}_history_index", tables.outbox)
        };
        Self {
            migration_name,
            tables,
        }
    }
}

impl MigrationName for DomainEventsHistoryIndexMigration {
    fn name(&self) -> &str {
        &self.migration_name
    }
}

#[async_trait]
impl MigrationTrait for DomainEventsHistoryIndexMigration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        self.tables
            .validate()
            .map_err(|err| DbErr::Custom(err.to_string()))?;
        let [_, _, replay, history, _, _] = specs(&self.tables);
        ensure_missing(manager.get_connection(), &[replay, history]).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        self.tables
            .validate()
            .map_err(|err| DbErr::Custom(err.to_string()))?;
        let db = manager.get_connection();
        let [_, _, _, history, _, _] = specs(&self.tables);
        if !indexes::definition_matches(db, &history).await? {
            return Ok(());
        }
        if db.get_database_backend() == DbBackend::MySql {
            db.execute_unprepared(&format!(
                "ALTER TABLE `{}` DROP INDEX `{}`",
                history.table, history.name
            ))
            .await?;
            return Ok(());
        }
        let (tx, schema) = indexes::begin_change(db, history.table).await?;
        if indexes::definition_matches(&tx, &history).await? {
            tx.execute_unprepared(&format!("DROP INDEX {schema}.{}", history.name))
                .await?;
        }
        tx.commit().await
    }
}

#[cfg(all(test, feature = "seaorm-sqlite"))]
mod tests {
    use crate::domain_events::{
        DomainEventTables, SqlDomainEventStore, domain_events_migrations_with_tables,
    };
    use crate::seaorm::index_exists;
    use sea_orm::{ConnectionTrait, Database, DbBackend, DbErr};
    use sea_orm_migration::SchemaManager;
    use std::time::UNIX_EPOCH;

    #[tokio::test]
    async fn sqlite_domain_event_index_ownership() {
        verify("sqlite::memory:").await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires KXED_TEST_AUTH_DATABASE_URL for PostgreSQL, MySQL or TiDB"]
    async fn shared_database_domain_event_index_ownership() {
        verify(&std::env::var("KXED_TEST_AUTH_DATABASE_URL").unwrap())
            .await
            .unwrap();
    }

    async fn verify(url: &str) -> Result<(), DbErr> {
        let db = Database::connect(url).await?;
        let manager = SchemaManager::new(&db);
        let seed = UNIX_EPOCH.elapsed().unwrap().as_nanos();
        let other = format!("d{seed:x}");
        let tables = DomainEventTables::with_prefix(&other).unwrap();
        let name = tables.outbox_history_index();
        let plan = domain_events_migrations_with_tables(tables.clone());
        db.execute_unprepared(&format!("CREATE TABLE {other} (id BIGINT)"))
            .await?;
        db.execute_unprepared(&format!("CREATE UNIQUE INDEX {name} ON {other} (id)"))
            .await?;
        let store = SqlDomainEventStore::new(db.clone())
            .with_tables(tables.clone())
            .unwrap();
        plan[1].down(&manager).await?;
        assert!(index_exists(&db, &other, &name).await?);
        let outcomes = [
            store.migrate_tables().await.is_ok(),
            store.migrate_tables().await.is_ok(),
            plan[0].up(&manager).await.is_ok(),
            plan[1].up(&manager).await.is_ok(),
        ];
        plan[1].down(&manager).await?;
        assert!(index_exists(&db, &other, &name).await?, "{outcomes:?}");
        assert_eq!(outcomes, [db.get_database_backend() == DbBackend::MySql; 4]);
        assert!(!index_exists(&db, &tables.outbox, &name).await?);
        db.execute_unprepared(&format!("DROP TABLE {other}"))
            .await?;
        let [(claim, _), ..] = tables.outbox_indexes();
        let drop = if db.get_database_backend() == DbBackend::MySql {
            format!("DROP INDEX {claim} ON {}", tables.outbox)
        } else {
            format!("DROP INDEX {claim}")
        };
        db.execute_unprepared(&drop).await?;
        store.migrate_tables().await?;
        assert!(index_exists(&db, &tables.outbox, &claim).await?);
        assert!(index_exists(&db, &tables.outbox, &name).await?);
        plan[1].down(&manager).await?;
        assert!(!index_exists(&db, &tables.outbox, &name).await?);
        assert!(index_exists(&db, &tables.outbox, &tables.outbox_replay_index()).await?);
        for kind in ["INDEX", "UNIQUE INDEX"] {
            db.execute_unprepared(&format!("CREATE {kind} {name} ON {} (id)", tables.outbox))
                .await?;
            plan[1].down(&manager).await?;
            assert!(index_exists(&db, &tables.outbox, &name).await?, "{kind}");
            let ddl = if db.get_database_backend() == DbBackend::MySql {
                format!("DROP INDEX {name} ON {}", tables.outbox)
            } else {
                format!("DROP INDEX {name}")
            };
            db.execute_unprepared(&ddl).await?;
        }
        plan[1].up(&manager).await?;
        plan[0].down(&manager).await
    }
}
