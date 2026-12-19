use crate::auth::{AuthTables, OAuthTables, SqlAuthStore, SqlOAuthIdentityStore};
use crate::domain_events::{DomainEventTables, SqlDomainEventStore};
use crate::seaorm::audit::history_migrations;
use crate::seaorm::sea_orm_migration::{MigrationTrait, MigratorTrait, SchemaManager};
use crate::state_machine::store::SqlStateMachineStore;
use crate::state_machine::StateMachineTables;
use kxed_core::audit::ActorIdKind;
use sea_orm::sea_query::{Alias, IntoIden};
use sea_orm::{ConnectionTrait, Database, DbBackend, Statement};

struct AppMigrator;

impl MigratorTrait for AppMigrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        Vec::new()
    }

    fn migration_table_name() -> sea_orm::DynIden {
        Alias::new("gw_websites_migrations").into_iden()
    }
}

const TABLES: [&str; 10] = [
    "ws_domain_outbox",
    "ws_domain_inbox",
    "ws_domain_watermark",
    "ws_sm_instances",
    "ws_sm_transitions",
    "websites_auth_subjects",
    "websites_auth_records",
    "websites_oauth_identities",
    "kxed_audit_log",
    "gw_websites_migrations",
];

fn has_chinese(text: &str) -> bool {
    text.chars()
        .any(|ch| ('\u{4e00}'..='\u{9fff}').contains(&ch))
}

pub(super) async fn verify(db: &impl ConnectionTrait, tables: &[&str]) {
    for &table in tables {
        let row = db
            .query_one_raw(Statement::from_sql_and_values(
                DbBackend::MySql,
                "SELECT TABLE_COMMENT FROM information_schema.TABLES \
                 WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ?",
                [table.into()],
            ))
            .await
            .unwrap()
            .unwrap_or_else(|| panic!("missing table {table}"));
        let comment: String = row.try_get_by_index(0).unwrap();
        assert!(has_chinese(&comment), "{table} table comment: {comment:?}");
        let columns = db
            .query_all_raw(Statement::from_sql_and_values(
                DbBackend::MySql,
                "SELECT COLUMN_NAME, COLUMN_COMMENT FROM information_schema.COLUMNS \
                 WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ?",
                [table.into()],
            ))
            .await
            .unwrap();
        assert!(!columns.is_empty());
        for row in columns {
            let name: String = row.try_get_by_index(0).unwrap();
            let comment: String = row.try_get_by_index(1).unwrap();
            assert!(
                has_chinese(&comment),
                "{table}.{name} column comment: {comment:?}"
            );
        }
        let indexes = db
            .query_all_raw(Statement::from_sql_and_values(
                DbBackend::MySql,
                "SELECT INDEX_NAME, INDEX_COMMENT FROM information_schema.STATISTICS \
                 WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ? AND SEQ_IN_INDEX = 1",
                [table.into()],
            ))
            .await
            .unwrap();
        for row in indexes {
            let name: String = row.try_get_by_index(0).unwrap();
            if name == "PRIMARY" {
                continue;
            }
            let comment: String = row.try_get_by_index(1).unwrap();
            assert!(
                has_chinese(&comment),
                "{table}.{name} index comment: {comment:?}"
            );
        }
    }
}

pub(super) async fn strip_comments(
    db: &impl ConnectionTrait,
    tables: &[&str],
    column_comments_from_create: &[&str],
) {
    for &table in tables {
        db.execute_unprepared(&format!("ALTER TABLE `{table}` COMMENT = ''"))
            .await
            .unwrap();
        if !column_comments_from_create.contains(&table) {
            let column = db
                .query_one_raw(Statement::from_sql_and_values(
                    DbBackend::MySql,
                    "SELECT COLUMN_NAME, COLUMN_TYPE FROM information_schema.COLUMNS \
                     WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ? \
                       AND IS_NULLABLE = 'NO' AND COLUMN_DEFAULT IS NULL AND EXTRA = '' LIMIT 1",
                    [table.into()],
                ))
                .await
                .unwrap()
                .unwrap_or_else(|| panic!("no strippable column on {table}"));
            let name: String = column.try_get_by_index(0).unwrap();
            let kind: String = column.try_get_by_index(1).unwrap();
            db.execute_unprepared(&format!(
                "ALTER TABLE `{table}` MODIFY COLUMN `{name}` {kind} NOT NULL"
            ))
            .await
            .unwrap();
        }
        let index = db
            .query_one_raw(Statement::from_sql_and_values(
                DbBackend::MySql,
                "SELECT INDEX_NAME, CAST(NON_UNIQUE AS SIGNED), \
                 GROUP_CONCAT(COLUMN_NAME ORDER BY SEQ_IN_INDEX) \
                 FROM information_schema.STATISTICS \
                 WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ? AND INDEX_NAME <> 'PRIMARY' \
                 GROUP BY INDEX_NAME, NON_UNIQUE LIMIT 1",
                [table.into()],
            ))
            .await
            .unwrap();
        let Some(index) = index else {
            continue;
        };
        let index_name: String = index.try_get_by_index(0).unwrap();
        let non_unique: i64 = index.try_get_by_index(1).unwrap();
        let columns: String = index.try_get_by_index(2).unwrap();
        let kind = if non_unique == 0 {
            "UNIQUE INDEX"
        } else {
            "INDEX"
        };
        db.execute_unprepared(&format!("ALTER TABLE `{table}` DROP INDEX `{index_name}`"))
            .await
            .unwrap();
        db.execute_unprepared(&format!(
            "ALTER TABLE `{table}` ADD {kind} `{index_name}` ({columns})"
        ))
        .await
        .unwrap();
    }
}

#[tokio::test]
#[ignore = "requires KXED_TEST_COMMENTS_DATABASE_URL pointing to a disposable TiDB/MySQL database with no conflicting tables"]
async fn mysql_family_internal_tables_get_chinese_comments_on_create_and_upgrade() {
    let url = std::env::var("KXED_TEST_COMMENTS_DATABASE_URL").unwrap();
    let db = Database::connect(&url).await.unwrap();
    let domain_tables = DomainEventTables::with_prefix("ws").unwrap();
    let domain_store = SqlDomainEventStore::new(db.clone())
        .with_tables(domain_tables.clone())
        .unwrap();
    let state_tables = StateMachineTables::with_prefix("ws").unwrap();
    let auth_tables = AuthTables::with_prefix("websites").unwrap();
    let oauth_tables = OAuthTables::with_prefix("websites").unwrap();
    let manager = SchemaManager::new(&db);
    let run = || async {
        domain_store.migrate_tables().await.unwrap();
        SqlStateMachineStore::migrate_with_tables(&db, &state_tables)
            .await
            .unwrap();
        SqlAuthStore::migrate_with_tables(&db, ActorIdKind::BigInt, &auth_tables)
            .await
            .unwrap();
        SqlOAuthIdentityStore::migrate_with_tables(&db, &oauth_tables)
            .await
            .unwrap();
        for migration in history_migrations() {
            migration.up(&manager).await.unwrap();
        }
        AppMigrator::install(&db).await.unwrap();
    };
    run().await;
    verify(&db, &TABLES).await;
    strip_comments(&db, &TABLES, &[]).await;
    run().await;
    verify(&db, &TABLES).await;
}

#[cfg(all(
    feature = "auth-oauth-provider",
    feature = "auth-passkey",
    feature = "settings",
    feature = "i18n-db",
    feature = "cache-sql",
    feature = "notify",
    feature = "reliable-push-sql",
    feature = "rollups",
    feature = "webhook-sql",
    feature = "delivery-sql",
    feature = "session-sql",
    feature = "search",
))]
mod framework {
    use super::{strip_comments, verify};
    use crate::auth::provider::{oauth_provider_migrations, SqlOAuthProviderStore};
    use crate::auth::{SqlEntityStore, SqlPasskeyStore};
    use crate::cache::cache_migrations;
    use crate::delivery::delivery_migrations;
    use crate::i18n::translations_migrations;
    use crate::notify::NotifyStore;
    use crate::reliable_push::reliable_push_migrations;
    use crate::rollups::RollupStore;
    use crate::seaorm::sea_orm_migration::{MigrationTrait, SchemaManager};
    use crate::session::SqlSessionStore;
    use crate::settings::SettingsPlugin;
    use crate::webhook::{inbound_dedupe_migrations, webhook_outbox_migrations};
    use sea_orm::{ConnectionTrait, Database, DatabaseConnection, DbBackend, Statement};

    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        let mut all = SettingsPlugin::migrations();
        all.extend(translations_migrations());
        all.extend(cache_migrations());
        all.extend(NotifyStore::migrations());
        all.extend(reliable_push_migrations());
        all.extend(RollupStore::migrations("kxed_"));
        all.extend(webhook_outbox_migrations());
        all.extend(inbound_dedupe_migrations(None));
        all.extend(delivery_migrations());
        all.extend(oauth_provider_migrations());
        all
    }

    async fn run(db: &DatabaseConnection) {
        let manager = SchemaManager::new(db);
        for migration in migrations() {
            migration.up(&manager).await.unwrap();
        }
        SqlSessionStore::migrate(db).await.unwrap();
        crate::search::sync::migrate(db).await.unwrap();
        SqlPasskeyStore::new(db.clone())
            .unwrap()
            .ensure_schema()
            .await
            .unwrap();
        SqlEntityStore::new(db.clone())
            .ensure_schema()
            .await
            .unwrap();
        SqlOAuthProviderStore::new(db.clone())
            .ensure_schema()
            .await
            .unwrap();
    }

    async fn tables(db: &DatabaseConnection) -> Vec<String> {
        db.query_all_raw(Statement::from_string(
            DbBackend::MySql,
            "SELECT TABLE_NAME FROM information_schema.TABLES WHERE TABLE_SCHEMA = DATABASE()",
        ))
        .await
        .unwrap()
        .into_iter()
        .map(|row| row.try_get_by_index(0).unwrap())
        .collect()
    }

    #[tokio::test]
    #[ignore = "requires KXED_TEST_COMMENTS_DATABASE_URL pointing to an empty disposable TiDB/MySQL database"]
    async fn mysql_family_framework_tables_get_chinese_comments_on_create_and_upgrade() {
        let url = std::env::var("KXED_TEST_COMMENTS_DATABASE_URL").unwrap();
        let db = Database::connect(&url).await.unwrap();
        run(&db).await;
        let names = tables(&db).await;
        assert!(names.len() >= 40, "created tables: {names:?}");
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        verify(&db, &names).await;
        let provider = SqlOAuthProviderStore::new(db.clone());
        let tables = provider.tables();
        let provider_tables = [
            tables.clients.as_str(),
            tables.auth_codes.as_str(),
            tables.tokens.as_str(),
            tables.consents.as_str(),
            tables.device_codes.as_str(),
            tables.logout_deliveries.as_str(),
        ];
        strip_comments(&db, &names, &provider_tables).await;
        db.execute_unprepared(&format!(
            "ALTER TABLE `{}` MODIFY COLUMN `nonce` VARCHAR(256) NULL COMMENT 'OIDC nonce'",
            tables.auth_codes
        ))
        .await
        .unwrap();
        run(&db).await;
        verify(&db, &names).await;
    }
}
