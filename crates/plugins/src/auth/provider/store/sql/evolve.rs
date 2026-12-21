use super::ddl::cc;
use crate::auth::provider::OAuthProviderTables;
use crate::seaorm::SqlDialect;
use kxed_core::audit::timestamp_type;
use sea_orm::{ConnectionTrait, DbErr, Statement};

/// 幂等演进已存在表的增量列与索引（兼容 SQLite / PostgreSQL / MySQL / TiDB）。
pub(super) async fn evolve_schema(
    connection: &impl ConnectionTrait,
    sql_dialect: SqlDialect,
    tables: &OAuthProviderTables,
) -> Result<(), DbErr> {
    let ts = timestamp_type(sql_dialect);
    let mysql = sql_dialect.is_mysql_family();
    let client_cols = [
        (
            "client_type",
            format!(
                "VARCHAR(16) NOT NULL DEFAULT 'confidential'{}",
                cc(mysql, "客户端类型 confidential/public/device")
            ),
        ),
        (
            "description",
            format!("VARCHAR(1024) NULL{}", cc(mysql, "应用说明")),
        ),
        (
            "logo_uri",
            format!("VARCHAR(512) NULL{}", cc(mysql, "应用图标地址")),
        ),
        (
            "client_uri",
            format!("VARCHAR(512) NULL{}", cc(mysql, "应用首页地址")),
        ),
        (
            "policy_uri",
            format!("VARCHAR(512) NULL{}", cc(mysql, "隐私政策地址")),
        ),
        (
            "allowed_claims_json",
            format!("TEXT NULL{}", cc(mysql, "允许下发的 claims 白名单 JSON")),
        ),
        (
            "allowed_app_roles_json",
            format!("TEXT NULL{}", cc(mysql, "允许下发的应用角色白名单 JSON")),
        ),
        (
            "secrets_json",
            format!("TEXT NULL{}", cc(mysql, "多密钥哈希与宽限期列表 JSON")),
        ),
        (
            "last_used_at",
            format!("{ts} NULL{}", cc(mysql, "客户端最近使用时刻 UTC")),
        ),
    ];
    for (col, def) in client_cols {
        ensure_column(connection, &tables.clients, col, &def).await?;
    }
    let logout_cols = [
        (
            "lease_owner",
            format!(
                "VARCHAR(128) NULL{}",
                cc(mysql, "当前认领投递任务的实例标识")
            ),
        ),
        (
            "lease_until",
            format!("{ts} NULL{}", cc(mysql, "投递租约到期时刻 UTC")),
        ),
    ];
    for (col, def) in logout_cols {
        ensure_column(connection, &tables.logout_deliveries, col, &def).await?;
    }
    let indexes = [
        (
            &tables.tokens,
            format!("idx_{}_cid", tables.tokens),
            "client_id",
            "按客户端查询令牌",
        ),
        (
            &tables.tokens,
            format!("idx_{}_cid_sub", tables.tokens),
            "client_id, subject",
            "按客户端与主体查询令牌",
        ),
        (
            &tables.consents,
            format!("idx_{}_cid", tables.consents),
            "client_id",
            "按客户端查询同意记录",
        ),
        (
            &tables.logout_deliveries,
            format!("idx_{}_lease", tables.logout_deliveries),
            "status, lease_until",
            "按状态与租约到期时刻抢占未锁定或租约过期的投递任务",
        ),
    ];
    for (table, idx_name, cols, comment) in indexes {
        ensure_index(connection, sql_dialect, table, &idx_name, cols, comment).await?;
    }
    Ok(())
}

async fn ensure_column(
    connection: &impl ConnectionTrait,
    table: &str,
    column: &str,
    definition: &str,
) -> Result<(), DbErr> {
    let backend = connection.get_database_backend();
    let probe =
        Statement::from_string(backend, format!("SELECT {column} FROM {table} WHERE 1 = 0"));
    if connection.query_one_raw(probe).await.is_ok() {
        return Ok(());
    }
    let alter = Statement::from_string(
        backend,
        format!("ALTER TABLE {table} ADD COLUMN {column} {definition}"),
    );
    connection.execute_raw(alter).await?;
    Ok(())
}

async fn ensure_index(
    connection: &impl ConnectionTrait,
    sql_dialect: SqlDialect,
    table: &str,
    index_name: &str,
    columns: &str,
    comment: &str,
) -> Result<(), DbErr> {
    let backend = connection.get_database_backend();
    if sql_dialect.is_mysql_family() {
        let probe = Statement::from_string(
            backend,
            format!(
                "SELECT 1 FROM information_schema.STATISTICS \
                 WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = '{table}' \
                 AND INDEX_NAME = '{index_name}' LIMIT 1"
            ),
        );
        if matches!(connection.query_one_raw(probe).await, Ok(Some(_))) {
            return Ok(());
        }
        let escaped = comment.replace('\'', "''");
        let stmt = Statement::from_string(
            backend,
            format!("CREATE INDEX {index_name} ON {table} ({columns}) COMMENT '{escaped}'"),
        );
        if let Err(err) = connection.execute_raw(stmt).await {
            let msg = err.to_string();
            if !msg.contains("Duplicate key name") && !msg.contains("1061") {
                return Err(err);
            }
        }
        return Ok(());
    }
    let stmt = Statement::from_string(
        backend,
        format!("CREATE INDEX IF NOT EXISTS {index_name} ON {table} ({columns})"),
    );
    connection.execute_raw(stmt).await?;
    Ok(())
}
