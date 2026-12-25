use super::unavailable;
use crate::seaorm::SqlDialect;
use crate::seaorm::lock_for_ddl_named;
use crate::seaorm::sql::MYSQL_OPTIONS;
use crate::seaorm::sql::comments::{
    self, CommentedColumn, CommentedIndex, TableComments, column_comment, table_comment,
};
use crate::seaorm::sql::indexes::{self, Index};
use crate::session::SessionTables;
use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, TransactionTrait};
use tower_sessions_core::session_store::{self, Error};

const RECORDS_TABLE_COMMENT: &str = "会话记录：每行保存一个浏览器会话的序列化数据与过期时间";
const LEASES_TABLE_COMMENT: &str = "会话并发租约：同会话多请求互斥的短期租约";
const RECORDS_EXPIRY_INDEX_COMMENT: &str = "按过期时刻清理会话记录";
const LEASES_EXPIRY_INDEX_COMMENT: &str = "按过期时刻清理会话租约";

/// 表与索引齐备时仅查系统目录跳过 DDL；缺失时在 PostgreSQL 上通过带 `lock_timeout` 的事务与 advisory lock 执行建表。
pub(super) async fn migrate(
    database: &DatabaseConnection,
    tables: &SessionTables,
) -> session_store::Result<()> {
    tables
        .validate()
        .map_err(|error| Error::Backend(error.to_string()))?;
    let records = &tables.records;
    let leases = &tables.leases;
    let indexes = [
        Index::new(records, tables.records_expiry_index(), "expires_at")
            .with_comment(RECORDS_EXPIRY_INDEX_COMMENT),
        Index::new(leases, tables.leases_expiry_index(), "expires_unix_ms")
            .with_comment(LEASES_EXPIRY_INDEX_COMMENT),
    ];
    let probe_records = format!("SELECT id, bytes, expires_at FROM {records} WHERE 1 = 0");
    let probe_leases = format!("SELECT id, owner, expires_unix_ms FROM {leases} WHERE 1 = 0");
    let probes = [probe_records.as_str(), probe_leases.as_str()];
    if indexes::current(database, &probes, &indexes)
        .await
        .map_err(unavailable)?
    {
        return ensure_comments(database, tables).await;
    }
    let backend = database.get_database_backend();
    if backend != DbBackend::Postgres {
        return create(database, backend, tables, &indexes).await;
    }
    // PostgreSQL 并发执行 CREATE IF NOT EXISTS 仍可能触发系统目录唯一约束冲突，需先取全局 DDL 锁。
    let transaction = database.begin().await.map_err(unavailable)?;
    let lock_name = format!("session:{records}");
    lock_for_ddl_named(&transaction, &lock_name)
        .await
        .map_err(unavailable)?;
    create(&transaction, backend, tables, &indexes).await?;
    transaction.commit().await.map_err(unavailable)
}

/// 供 SeaORM 迁移条目在任意 [`ConnectionTrait`]（含迁移事务连接）上幂等建表与补齐索引/注释。
#[cfg(feature = "seaorm-migration")]
pub(super) async fn migrate_connection(
    database: &impl ConnectionTrait,
    tables: &SessionTables,
) -> session_store::Result<()> {
    tables
        .validate()
        .map_err(|error| Error::Backend(error.to_string()))?;
    let indexes = [
        Index::new(&tables.records, tables.records_expiry_index(), "expires_at")
            .with_comment(RECORDS_EXPIRY_INDEX_COMMENT),
        Index::new(
            &tables.leases,
            tables.leases_expiry_index(),
            "expires_unix_ms",
        )
        .with_comment(LEASES_EXPIRY_INDEX_COMMENT),
    ];
    create(database, database.get_database_backend(), tables, &indexes).await
}

/// MySQL `BLOB` 上限仅 64 KiB，使用 `MEDIUMBLOB`（16 MiB）承载最高 1 MiB 的 `session.max_record_bytes`。
async fn create(
    database: &impl ConnectionTrait,
    backend: DbBackend,
    tables: &SessionTables,
    indexes: &[Index<'_>; 2],
) -> session_store::Result<()> {
    let records = &tables.records;
    let leases = &tables.leases;
    let dialect = SqlDialect::MySql;
    let (blob, options, expiry, lease_expiry, rc, lc, tc_records, tc_leases) = match backend {
        DbBackend::MySql => (
            "MEDIUMBLOB",
            MYSQL_OPTIONS,
            indexes[0].inline(),
            indexes[1].inline(),
            column_comment(dialect, "会话 ID，主键"),
            column_comment(dialect, "租约持有者标识"),
            table_comment(dialect, RECORDS_TABLE_COMMENT),
            table_comment(dialect, LEASES_TABLE_COMMENT),
        ),
        DbBackend::Postgres => (
            "BYTEA",
            "",
            String::new(),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
        ),
        _ => (
            "BLOB",
            "",
            String::new(),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
        ),
    };
    let c = |text| {
        if backend == DbBackend::MySql {
            column_comment(dialect, text)
        } else {
            String::new()
        }
    };
    let statements = [
        format!("CREATE TABLE IF NOT EXISTS {records} (
            id VARCHAR(64) NOT NULL PRIMARY KEY{rc}, bytes {blob} NOT NULL{}, expires_at BIGINT NOT NULL{}{expiry}
        ){options}{tc_records}",
            c("会话数据序列化字节"),
            c("会话到期时刻，Unix 毫秒 UTC")
        ),
        format!("CREATE TABLE IF NOT EXISTS {leases} (
            id VARCHAR(64) NOT NULL PRIMARY KEY{}, owner VARCHAR(32) NOT NULL{lc}, \
            expires_unix_ms BIGINT NOT NULL{}{lease_expiry}
        ){options}{tc_leases}",
            c("会话 ID，主键"),
            c("租约到期时刻，Unix 毫秒 UTC")
        ),
    ];
    crate::seaorm::sql::execute_statements(database, &statements)
        .await
        .map_err(unavailable)?;
    indexes::ensure(database, indexes)
        .await
        .map_err(unavailable)?;
    ensure_comments(database, tables).await
}

/// 为已存在的 MySQL / TiDB 会话表补齐表、列与索引注释；其余方言直接返回。
pub(super) async fn ensure_comments(
    database: &impl ConnectionTrait,
    tables: &SessionTables,
) -> session_store::Result<()> {
    if database.get_database_backend() != DbBackend::MySql {
        return Ok(());
    }
    let dialect = SqlDialect::MySql;
    let specs = [
        TableComments {
            table: &tables.records,
            comment: RECORDS_TABLE_COMMENT,
            columns: vec![
                CommentedColumn {
                    name: "id",
                    definition: "VARCHAR(64) NOT NULL".into(),
                    comment: "会话 ID，主键",
                },
                CommentedColumn {
                    name: "bytes",
                    definition: "MEDIUMBLOB NOT NULL".into(),
                    comment: "会话数据序列化字节",
                },
                CommentedColumn {
                    name: "expires_at",
                    definition: "BIGINT NOT NULL".into(),
                    comment: "会话到期时刻，Unix 毫秒 UTC",
                },
            ],
            indexes: vec![CommentedIndex {
                name: tables.records_expiry_index(),
                unique: false,
                columns: "expires_at",
                comment: RECORDS_EXPIRY_INDEX_COMMENT,
            }],
        },
        TableComments {
            table: &tables.leases,
            comment: LEASES_TABLE_COMMENT,
            columns: vec![
                CommentedColumn {
                    name: "id",
                    definition: "VARCHAR(64) NOT NULL".into(),
                    comment: "会话 ID，主键",
                },
                CommentedColumn {
                    name: "owner",
                    definition: "VARCHAR(32) NOT NULL".into(),
                    comment: "租约持有者标识",
                },
                CommentedColumn {
                    name: "expires_unix_ms",
                    definition: "BIGINT NOT NULL".into(),
                    comment: "租约到期时刻，Unix 毫秒 UTC",
                },
            ],
            indexes: vec![CommentedIndex {
                name: tables.leases_expiry_index(),
                unique: false,
                columns: "expires_unix_ms",
                comment: LEASES_EXPIRY_INDEX_COMMENT,
            }],
        },
    ];
    for spec in &specs {
        comments::ensure(database, dialect, spec)
            .await
            .map_err(unavailable)?;
    }
    Ok(())
}
