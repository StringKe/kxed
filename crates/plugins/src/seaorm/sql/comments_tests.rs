use crate::auth::{
    AuthTables, OAuthTables, SqlAuthStore, SqlAuthzAuditSink, SqlOAuthIdentityStore,
};
use crate::domain_events::{DomainEventTables, SqlDomainEventStore};
use crate::seaorm::audit::history::table::ensure_comments_with;
use crate::seaorm::audit::{history_migrations, AuditTables};
use crate::seaorm::sea_orm_migration::{MigrationTrait, MigratorTrait, SchemaManager};
use crate::seaorm::SqlDialect;
use crate::state_machine::store::SqlStateMachineStore;
use crate::state_machine::StateMachineTables;
use kxed_core::audit::ActorIdKind;
use sea_orm::sea_query::{Alias, IntoIden};
use sea_orm::{ConnectionTrait, Database, DbBackend, Statement};
use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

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

pub(super) async fn verify(
    db: &impl ConnectionTrait,
    tables: &[&str],
    require_index_comments: bool,
) {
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
        if !require_index_comments {
            continue;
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
    }
}

fn row_i64(row: &sea_orm::QueryResult, index: usize) -> Option<i64> {
    row.try_get_by_index::<i64>(index)
        .ok()
        .or_else(|| {
            row.try_get_by_index::<u64>(index)
                .ok()
                .and_then(|v| i64::try_from(v).ok())
        })
        .or_else(|| {
            row.try_get_by_index::<String>(index)
                .ok()
                .and_then(|s| s.parse().ok())
        })
}

async fn ddl_jobs_for_db(
    db: &impl ConnectionTrait,
    db_name: &str,
    after_job_id: i64,
) -> Vec<(i64, String, i64)> {
    let rows = db
        .query_all_raw(Statement::from_string(
            DbBackend::MySql,
            "ADMIN SHOW DDL JOBS 100".to_owned(),
        ))
        .await
        .unwrap();
    rows.into_iter()
        .filter_map(|row| {
            let id = row_i64(&row, 0)?;
            let schema: String = row.try_get_by_index(1).ok()?;
            let job_type: String = row.try_get_by_index(3).ok()?;
            let row_count = row_i64(&row, 7).unwrap_or(0);
            (id > after_job_id && schema.eq_ignore_ascii_case(db_name))
                .then_some((id, job_type, row_count))
        })
        .collect()
}

async fn latest_ddl_job_id(db: &impl ConnectionTrait) -> i64 {
    db.query_one_raw(Statement::from_string(
        DbBackend::MySql,
        "ADMIN SHOW DDL JOBS 1".to_owned(),
    ))
    .await
    .unwrap()
    .and_then(|row| row_i64(&row, 0))
    .unwrap_or(0)
}

async fn index_comments(db: &impl ConnectionTrait, table: &str) -> HashMap<String, String> {
    db.query_all_raw(Statement::from_sql_and_values(
        DbBackend::MySql,
        "SELECT INDEX_NAME, INDEX_COMMENT FROM information_schema.STATISTICS \
         WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ? AND SEQ_IN_INDEX = 1",
        [table.into()],
    ))
    .await
    .unwrap()
    .into_iter()
    .map(|row| {
        (
            row.try_get_by_index::<String>(0).unwrap(),
            row.try_get_by_index::<String>(1).unwrap(),
        )
    })
    .collect()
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
    verify(&db, &TABLES, true).await;
    strip_comments(&db, &TABLES, &[]).await;
    run().await;
    verify(&db, &TABLES, false).await;
}

#[tokio::test]
#[ignore = "requires local TiDB on KXED_TEST_TIDB_BASE_URL or 127.0.0.1:4000"]
async fn tidb_audit_log_comments_never_rebuilds_existing_indexes_and_recovers_missing() {
    let base = std::env::var("KXED_TEST_TIDB_BASE_URL")
        .unwrap_or_else(|_| "mysql://root@127.0.0.1:4000".to_owned());
    let admin = Database::connect(&base).await.unwrap();
    let suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_micros();
    let db_name = format!("kxed_comments_ddl_{}_{suffix}", std::process::id());
    admin
        .execute_unprepared(&format!("CREATE DATABASE `{db_name}`"))
        .await
        .unwrap();
    let test_result = async {
        let db = Database::connect(&format!("{}/{db_name}", base.trim_end_matches('/')))
            .await
            .unwrap();
        let tables = AuditTables::default();
        db.execute_unprepared(
            "CREATE TABLE kxed_audit_log (
                id BIGINT NOT NULL PRIMARY KEY,
                kind VARCHAR(16) NOT NULL,
                subject VARCHAR(64) NOT NULL,
                subject_id VARCHAR(255) NOT NULL,
                tenant_id VARCHAR(255) NOT NULL,
                action VARCHAR(32) NOT NULL,
                changes MEDIUMTEXT NOT NULL,
                actor_type VARCHAR(64) NOT NULL,
                actor_id VARCHAR(255) NOT NULL,
                created_at DATETIME(6) NOT NULL,
                INDEX kxed_audit_log_subject (kind, subject, tenant_id, subject_id, created_at),
                INDEX kxed_audit_log_created_at_id (created_at, id),
                INDEX kxed_audit_log_actor_created_at_id (actor_id, created_at, id)
            ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin",
        )
        .await
        .unwrap();
        for id in 1..=3 {
            db.execute_unprepared(&format!(
                "INSERT INTO kxed_audit_log VALUES \
                 ({id}, 'entity', 'order', '{id}', 't1', 'create', '{{}}', 'user', 'u1', \
                  '2026-12-20 00:00:0{id}.000000')"
            ))
            .await
            .unwrap();
        }
        let before_upgrade = latest_ddl_job_id(&db).await;
        let manager = SchemaManager::new(&db);
        for migration in history_migrations() {
            migration.up(&manager).await.unwrap();
        }
        let sink = SqlAuthzAuditSink::new(db.clone());
        sink.ensure_schema().await.unwrap();
        verify(&db, &["kxed_audit_log"], false).await;
        let upgrade_jobs = ddl_jobs_for_db(&db, &db_name, before_upgrade).await;
        assert!(
            !upgrade_jobs.is_empty(),
            "expected merged table/column comment DDL"
        );
        for (_, job_type, row_count) in &upgrade_jobs {
            assert!(
                !job_type.contains("drop index") && !job_type.contains("add index"),
                "must not rebuild existing indexes: {upgrade_jobs:?}"
            );
            assert_eq!(
                *row_count, 0,
                "comment DDL must not reorg rows: {upgrade_jobs:?}"
            );
        }
        let idempotent_mark = latest_ddl_job_id(&db).await;
        ensure_comments_with(&db, SqlDialect::TiDb, &tables)
            .await
            .unwrap();
        sink.ensure_schema().await.unwrap();
        let repeat_jobs = ddl_jobs_for_db(&db, &db_name, idempotent_mark).await;
        assert!(
            repeat_jobs.is_empty(),
            "repeat ensure must issue zero DDL: {repeat_jobs:?}"
        );
        db.execute_unprepared(
            "ALTER TABLE kxed_audit_log DROP INDEX kxed_audit_log_actor_created_at_id, COMMENT = ''",
        )
        .await
        .unwrap();
        let before_recover = latest_ddl_job_id(&db).await;
        let (r1, r2) = tokio::join!(
            ensure_comments_with(&db, SqlDialect::TiDb, &tables),
            ensure_comments_with(&db, SqlDialect::TiDb, &tables),
        );
        r1.unwrap();
        r2.unwrap();
        verify(&db, &["kxed_audit_log"], false).await;
        let recover_jobs = ddl_jobs_for_db(&db, &db_name, before_recover).await;
        assert!(
            recover_jobs
                .iter()
                .all(|(_, kind, _)| !kind.contains("drop index")),
            "recovery must never drop existing indexes: {recover_jobs:?}"
        );
        let indexes = index_comments(&db, "kxed_audit_log").await;
        assert!(indexes.contains_key("kxed_audit_log_subject"));
        assert!(indexes.contains_key("kxed_audit_log_created_at_id"));
        assert!(has_chinese(
            indexes
                .get("kxed_audit_log_actor_created_at_id")
                .expect("missing index must be recreated")
        ));
    };
    let outcome = std::panic::AssertUnwindSafe(test_result);
    let result = futures_util::FutureExt::catch_unwind(outcome).await;
    let _ = admin
        .execute_unprepared(&format!("DROP DATABASE IF EXISTS `{db_name}`"))
        .await;
    if let Err(payload) = result {
        std::panic::resume_unwind(payload);
    }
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
        verify(&db, &names, true).await;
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
        verify(&db, &names, false).await;
    }
}
