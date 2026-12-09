use super::{begin_detached, dialect, unavailable, AuthError, AuthTables};
use crate::auth::UnavailableCause;
use crate::seaorm::{lock_for_ddl_named, schema_current};
use kxed_core::audit::{audit_column_definitions, ActorIdKind, SqlDialect, AUDIT_COLUMNS};
use kxed_core::database::ErrorCause;
use sea_orm::{ConnectionTrait, DatabaseConnection, TransactionOptions};
use std::fmt;

const SUBJECT_COLUMNS: [&str; 2] = ["namespace", "account"];
const RECORD_COLUMNS: [&str; 9] = [
    "namespace",
    "id",
    "account",
    "device",
    "expires_at",
    "idle_secs",
    "last_seen_at",
    "cookie_id",
    "body",
];

/// 已存在的表缺本版本的列。`CREATE TABLE IF NOT EXISTS` 对它不起作用，放行会让之后每条查询都失败成 503。
pub(crate) struct SchemaMismatch {
    table: String,
    missing: Vec<&'static str>,
}

impl fmt::Display for SchemaMismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "table {} lacks columns {}; stop every process, drop {} and start again so it is recreated",
            self.table,
            self.missing.join(", "),
            self.table
        )
    }
}

pub(crate) enum MigrateError {
    Store(AuthError),
    Mismatch(SchemaMismatch),
}

impl From<AuthError> for MigrateError {
    fn from(error: AuthError) -> Self {
        Self::Store(error)
    }
}

impl fmt::Display for MigrateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Store(error) => error.fmt(f),
            Self::Mismatch(mismatch) => mismatch.fmt(f),
        }
    }
}

impl MigrateError {
    pub(crate) fn into_auth(self) -> AuthError {
        match self {
            Self::Store(error) => error,
            Self::Mismatch(mismatch) => {
                AuthError::unavailable_detailed(UnavailableCause::StoreCorrupt, mismatch)
            }
        }
    }
}

/// 结构完整时只读目录，不执行 DDL；缺结构时 PostgreSQL 在带 `lock_timeout` 的事务里建，遇写事务持锁时失败而不是排队。
pub(super) async fn migrate(
    database: &DatabaseConnection,
    kind: ActorIdKind,
    tables: &AuthTables,
) -> Result<(), MigrateError> {
    tables.validate().map_err(|_| AuthError::Invalid)?;
    let probes = probes(tables);
    let account_index = tables.account_index();
    let expiry_index = tables.expiry_index();
    let indexes = [account_index.as_str(), expiry_index.as_str()];
    if schema_current(database, &probes, &indexes)
        .await
        .map_err(unavailable)?
    {
        return Ok(());
    }
    if let Some(mismatch) = mismatch(database, tables).await? {
        return Err(MigrateError::Mismatch(mismatch));
    }
    let dialect = dialect(database).await?;
    if dialect == SqlDialect::Postgres {
        let transaction = begin_detached(database, TransactionOptions::default()).await?;
        let lock_name = format!("auth_stateful:{}", tables.records);
        lock_for_ddl_named(&transaction, &lock_name)
            .await
            .map_err(unavailable)?;
        create(&transaction, dialect, kind, tables).await?;
        Ok(transaction.commit().await.map_err(unavailable)?)
    } else {
        Ok(create(database, dialect, kind, tables).await?)
    }
}

fn columns(is_subjects: bool) -> impl Iterator<Item = &'static str> {
    let own: &[&'static str] = if is_subjects {
        &SUBJECT_COLUMNS
    } else {
        &RECORD_COLUMNS
    };
    own.iter().chain(AUDIT_COLUMNS.iter()).copied()
}

fn probes(tables: &AuthTables) -> [String; 2] {
    [
        (tables.subjects.as_str(), true),
        (tables.records.as_str(), false),
    ]
    .map(|(table, is_subjects)| {
        let columns = columns(is_subjects).collect::<Vec<_>>().join(", ");
        format!("SELECT {columns} FROM {table} WHERE 1 = 0")
    })
}

/// 逐列只读探测已存在的表；连接或瞬时错误按不可用返回，不误报成结构不符。
async fn mismatch(
    database: &DatabaseConnection,
    tables: &AuthTables,
) -> Result<Option<SchemaMismatch>, AuthError> {
    for (table, is_subjects) in [
        (tables.subjects.as_str(), true),
        (tables.records.as_str(), false),
    ] {
        if !selects(database, &format!("SELECT 1 FROM {table} WHERE 1 = 0")).await? {
            continue;
        }
        let mut missing = Vec::new();
        for column in columns(is_subjects) {
            if !selects(
                database,
                &format!("SELECT {column} FROM {table} WHERE 1 = 0"),
            )
            .await?
            {
                missing.push(column);
            }
        }
        if missing.is_empty() {
            continue;
        }
        return Ok(Some(SchemaMismatch {
            table: table.to_owned(),
            missing,
        }));
    }
    Ok(None)
}

async fn selects(database: &DatabaseConnection, sql: &str) -> Result<bool, AuthError> {
    match database.execute_unprepared(sql).await {
        Ok(_) => Ok(true),
        Err(error) => {
            let cause = ErrorCause::of(&error);
            if cause.connection || cause.transient {
                Err(unavailable(error))
            } else {
                Ok(false)
            }
        }
    }
}

async fn create(
    database: &impl ConnectionTrait,
    dialect: SqlDialect,
    kind: ActorIdKind,
    tables: &AuthTables,
) -> Result<(), AuthError> {
    let mysql = dialect.is_mysql_family();
    let audit = audit_column_definitions(dialect, kind);
    let options = if mysql {
        " ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin"
    } else {
        ""
    };
    let subjects = &tables.subjects;
    let records = &tables.records;
    let account_idx = tables.account_index();
    let expiry_idx = tables.expiry_index();
    database
        .execute_unprepared(&format!(
            "CREATE TABLE IF NOT EXISTS {subjects} (
    namespace VARCHAR(64) NOT NULL, account VARCHAR(64) NOT NULL,
    {audit},
    PRIMARY KEY (namespace, account)
){options}"
        ))
        .await
        .map_err(unavailable)?;
    let indexes = if mysql {
        format!(", INDEX {account_idx} (namespace, account), INDEX {expiry_idx} (namespace, expires_at)")
    } else {
        String::new()
    };
    database
        .execute_unprepared(&format!(
            "CREATE TABLE IF NOT EXISTS {records} (
    namespace VARCHAR(64) NOT NULL, id VARCHAR(32) NOT NULL, account VARCHAR(64) NOT NULL,
    device VARCHAR(128) NOT NULL, expires_at BIGINT NOT NULL, idle_secs BIGINT NOT NULL,
    last_seen_at BIGINT NOT NULL, cookie_id VARCHAR(256) NULL, body TEXT NOT NULL,
    {audit},
    PRIMARY KEY (namespace, id){indexes}
){options}"
        ))
        .await
        .map_err(unavailable)?;
    if !mysql {
        for (index, column) in [(&account_idx, "account"), (&expiry_idx, "expires_at")] {
            database
                .execute_unprepared(&format!(
                    "CREATE INDEX IF NOT EXISTS {index} ON {records} (namespace, {column})"
                ))
                .await
                .map_err(unavailable)?;
        }
    }
    Ok(())
}
