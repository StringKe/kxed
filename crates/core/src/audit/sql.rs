use super::{ActorIdKind, MAX_ACTOR_TYPE_BYTES};

/// 框架内部表建表用的方言。业务表通过 SeaORM 实体声明同一组列。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SqlDialect {
    Postgres,
    MySql,
    /// 走 MySQL 协议，列类型与 MySQL 相同；列默认值不接受 `UTC_TIMESTAMP`。
    TiDb,
    Sqlite,
}

/// 在 MySQL 协议连接上区分 MySQL 与 TiDB 的语句，结果列名为 `version`。
pub const MYSQL_VERSION_QUERY: &str = "SELECT CAST(VERSION() AS CHAR) AS version";

/// MySQL / TiDB 内部表统一的建表选项（InnoDB + utf8mb4_bin，避免大小写不敏感与 3 字节 utf8 截断）。
pub const MYSQL_TABLE_OPTIONS: &str = " ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin";

impl SqlDialect {
    /// MySQL 与 TiDB 共用列类型和值编码。
    pub fn is_mysql_family(self) -> bool {
        matches!(self, Self::MySql | Self::TiDb)
    }

    /// TiDB 的 `VERSION()` 形如 `8.0.11-TiDB-v8.5.8`。
    pub fn from_mysql_version(version: &str) -> Self {
        if version.contains("-TiDB-") {
            Self::TiDb
        } else {
            Self::MySql
        }
    }

    /// 按后端名称（如 `"postgres"`、`"mysql"`、`"tidb"`、`"sqlite"`）解析方言。
    pub fn from_backend_name(backend: &str) -> Option<Self> {
        match backend {
            "postgres" | "postgresql" => Some(Self::Postgres),
            "mysql" => Some(Self::MySql),
            "tidb" => Some(Self::TiDb),
            "sqlite" => Some(Self::Sqlite),
            _ => None,
        }
    }

    /// 方言对应的建表尾缀选项：MySQL/TiDB 为 [`MYSQL_TABLE_OPTIONS`]，其余为空。
    pub const fn table_options(self) -> &'static str {
        match self {
            Self::MySql | Self::TiDb => MYSQL_TABLE_OPTIONS,
            Self::Postgres | Self::Sqlite => "",
        }
    }

    /// 方言对应的雪花 `id` 主键列定义（`SnowflakeId` 63 位非负整数，统一由框架应用侧发号）。
    pub const fn snowflake_pk(self) -> &'static str {
        match self {
            Self::Postgres | Self::Sqlite | Self::MySql | Self::TiDb => {
                "id BIGINT NOT NULL PRIMARY KEY"
            }
        }
    }
}

pub const AUDIT_COLUMNS: [&str; 9] = [
    "created_at",
    "created_by_id",
    "created_by_type",
    "updated_at",
    "updated_by_id",
    "updated_by_type",
    "deleted_at",
    "deleted_by_id",
    "deleted_by_type",
];

/// 当前 UTC 时刻的 SQL 表达式。SQLite 没有微秒时钟，精确到毫秒；时刻列是按字典序比较的 TEXT，整秒去掉 `.000` 才与 SQLx 绑定 `OffsetDateTime` 的编码逐字一致。
pub fn now_expr(dialect: SqlDialect) -> &'static str {
    match dialect {
        SqlDialect::Postgres => "CURRENT_TIMESTAMP",
        SqlDialect::MySql => "UTC_TIMESTAMP(6)",
        // SQLx 连接默认 `time_zone='+00:00'`，会话时刻即 UTC。
        SqlDialect::TiDb => "CURRENT_TIMESTAMP(6)",
        SqlDialect::Sqlite => "replace(strftime('%Y-%m-%dT%H:%M:%f+00:00', 'now'), '.000+', '+')",
    }
}

pub fn timestamp_type(dialect: SqlDialect) -> &'static str {
    match dialect {
        SqlDialect::Postgres => "TIMESTAMPTZ(6)",
        SqlDialect::MySql | SqlDialect::TiDb => "DATETIME(6)",
        SqlDialect::Sqlite => "TEXT",
    }
}

pub fn actor_id_type(dialect: SqlDialect, kind: ActorIdKind) -> String {
    match (kind, dialect) {
        (ActorIdKind::BigInt, SqlDialect::Sqlite) => "INTEGER".to_owned(),
        (ActorIdKind::BigInt, _) => "BIGINT".to_owned(),
        (ActorIdKind::Uuid, SqlDialect::Postgres) => "UUID".to_owned(),
        (ActorIdKind::Uuid, SqlDialect::MySql | SqlDialect::TiDb) => "BINARY(16)".to_owned(),
        (ActorIdKind::Uuid, SqlDialect::Sqlite) => "BLOB".to_owned(),
        (ActorIdKind::Varchar(_), SqlDialect::Sqlite) => "TEXT".to_owned(),
        (ActorIdKind::Varchar(length), _) => format!("VARCHAR({length})"),
    }
}

/// id 列零值的 SQL 字面量，与 SeaORM 对同一 Rust 类型的编码一致。
pub fn actor_id_zero(dialect: SqlDialect, kind: ActorIdKind) -> &'static str {
    match (kind, dialect) {
        (ActorIdKind::BigInt, _) => "0",
        (ActorIdKind::Uuid, SqlDialect::Postgres) => "'00000000-0000-0000-0000-000000000000'",
        (ActorIdKind::Uuid, SqlDialect::MySql | SqlDialect::TiDb) => {
            "0x00000000000000000000000000000000"
        }
        (ActorIdKind::Uuid, SqlDialect::Sqlite) => "X'00000000000000000000000000000000'",
        (ActorIdKind::Varchar(_), _) => "''",
    }
}

/// 单个审计列的名称、不含 `COMMENT` 的列定义与中文注释。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditColumnPart {
    pub name: &'static str,
    pub definition: String,
    pub comment: &'static str,
}

/// 返回标准九个审计列的默认简体中文注释。
pub fn audit_column_comment(column: &str) -> Option<&'static str> {
    match column {
        "created_at" => Some("创建时间"),
        "created_by_id" => Some("创建人 ID"),
        "created_by_type" => Some("创建人类型"),
        "updated_at" => Some("更新时间"),
        "updated_by_id" => Some("更新人 ID"),
        "updated_by_type" => Some("更新人类型"),
        "deleted_at" => Some("软删除时间"),
        "deleted_by_id" => Some("删除人 ID"),
        "deleted_by_type" => Some("删除人类型"),
        _ => None,
    }
}

/// 九个审计列的拆解定义，供建表拼接与存量表补注释共用。
pub fn audit_column_parts(dialect: SqlDialect, kind: ActorIdKind) -> Vec<AuditColumnPart> {
    let time = timestamp_type(dialect);
    let id = actor_id_type(dialect, kind);
    let zero = actor_id_zero(dialect, kind);
    let now = match dialect {
        SqlDialect::Postgres => "CURRENT_TIMESTAMP".to_owned(),
        SqlDialect::TiDb => now_expr(dialect).to_owned(),
        SqlDialect::MySql | SqlDialect::Sqlite => format!("({})", now_expr(dialect)),
    };
    let mut parts = Vec::with_capacity(AUDIT_COLUMNS.len());
    let mut push = |name: &'static str, definition: String| {
        parts.push(AuditColumnPart {
            name,
            definition,
            comment: audit_column_comment(name).unwrap_or_default(),
        });
    };
    let [c_at, c_id, c_ty, u_at, u_id, u_ty, d_at, d_id, d_ty] = AUDIT_COLUMNS;
    push(c_at, format!("{time} NOT NULL DEFAULT {now}"));
    push(c_id, format!("{id} NOT NULL DEFAULT {zero}"));
    push(
        c_ty,
        format!("VARCHAR({MAX_ACTOR_TYPE_BYTES}) NOT NULL DEFAULT ''"),
    );
    push(u_at, format!("{time} NOT NULL DEFAULT {now}"));
    push(u_id, format!("{id} NOT NULL DEFAULT {zero}"));
    push(
        u_ty,
        format!("VARCHAR({MAX_ACTOR_TYPE_BYTES}) NOT NULL DEFAULT ''"),
    );
    push(d_at, format!("{time} NULL"));
    push(d_id, format!("{id} NULL"));
    push(d_ty, format!("VARCHAR({MAX_ACTOR_TYPE_BYTES}) NULL"));
    parts
}

/// 九个审计列的建表定义，以逗号分隔，可直接拼进 `CREATE TABLE`；MySQL / TiDB 附带中文列注释。
pub fn audit_column_definitions(dialect: SqlDialect, kind: ActorIdKind) -> String {
    audit_column_parts(dialect, kind)
        .into_iter()
        .map(|part| {
            let comment = if dialect.is_mysql_family() {
                format!(" COMMENT '{}'", part.comment.replace('\'', "''"))
            } else {
                String::new()
            };
            format!("{} {}{comment}", part.name, part.definition)
        })
        .collect::<Vec<_>>()
        .join(",\n    ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn column_definitions_cover_every_audit_column_once_per_dialect() {
        for dialect in [
            SqlDialect::Postgres,
            SqlDialect::MySql,
            SqlDialect::TiDb,
            SqlDialect::Sqlite,
        ] {
            for kind in [
                ActorIdKind::BigInt,
                ActorIdKind::Uuid,
                ActorIdKind::Varchar(64),
            ] {
                let definitions = audit_column_definitions(dialect, kind);
                let names: Vec<_> = definitions
                    .split(",\n    ")
                    .map(|column| column.split_once(' ').unwrap().0)
                    .collect();
                assert_eq!(names, AUDIT_COLUMNS, "{dialect:?} {kind:?}");
            }
        }
        assert!(
            audit_column_definitions(SqlDialect::MySql, ActorIdKind::Varchar(40))
                .contains("created_by_id VARCHAR(40) NOT NULL DEFAULT ''")
        );
        assert!(
            audit_column_definitions(SqlDialect::TiDb, ActorIdKind::BigInt)
                .contains("created_at DATETIME(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6)")
        );
    }
}
