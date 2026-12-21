use super::super::DeliveryTables;
use super::comments::ensure_comments;
use crate::seaorm::sea_orm::{ConnectionTrait, DbBackend, DbErr, Statement, Value};
use crate::seaorm::sql::comments::{column_comment, table_comment};
use crate::seaorm::sql::{execute_statements, snowflake_pk, statement};
use crate::seaorm::SqlDialect;
use kxed_core::database::derived_index_name;

pub(crate) fn create_statements(dialect: SqlDialect, tables: &DeliveryTables) -> Vec<String> {
    let mysql = dialect.is_mysql_family();
    let (id_col, options) = snowflake_pk(dialect);
    let c = |text| column_comment(dialect, text);
    let text_col = if mysql { "MEDIUMTEXT" } else { "TEXT" };
    let blob_col = match dialect {
        SqlDialect::MySql | SqlDialect::TiDb => "LONGBLOB",
        SqlDialect::Postgres => "BYTEA",
        SqlDialect::Sqlite => "BLOB",
    };

    let idx_bundle = derived_index_name(&tables.bundles, "app_channel_build");
    let idx_runtime = derived_index_name(&tables.runtimes, "app_channel_build");
    let idx_pack = derived_index_name(&tables.packs, "app_channel_pack_build");

    let bundle_inline = if mysql {
        format!(
            ", UNIQUE INDEX {idx_bundle} (app_id, channel, build){}",
            c("同一应用与通道下构建号唯一")
        )
    } else {
        String::new()
    };
    let runtime_inline = if mysql {
        format!(
            ", UNIQUE INDEX {idx_runtime} (app_id, channel, build){}",
            c("同一应用与通道下底座构建号唯一")
        )
    } else {
        String::new()
    };
    let pack_inline = if mysql {
        format!(
            ", UNIQUE INDEX {idx_pack} (app_id, channel, pack_id, build){}",
            c("同一应用、通道与分包下构建号唯一")
        )
    } else {
        String::new()
    };

    let mut stmts = vec![
        format!(
            "CREATE TABLE IF NOT EXISTS {} (\
                {id_col}{}, \
                app_id VARCHAR(128) NOT NULL{}, \
                channel VARCHAR(64) NOT NULL{}, \
                bundle_format VARCHAR(32) NOT NULL DEFAULT 'web_bundle'{}, \
                version VARCHAR(64) NOT NULL{}, \
                build BIGINT NOT NULL{}, \
                min_runtime VARCHAR(64) NOT NULL{}, \
                sha256 VARCHAR(64) NOT NULL{}, \
                size_bytes BIGINT NOT NULL{}, \
                file_name VARCHAR(191) NOT NULL{}, \
                release_key_id VARCHAR(128) NULL{}, \
                notes {text_col} NULL{}, \
                localized_notes_json {text_col} NOT NULL{}, \
                created_at_ms BIGINT NOT NULL{}\
                {bundle_inline}\
            ){options}{}",
            tables.bundles,
            c("发布记录 ID（雪花编号）"),
            c("应用标识"),
            c("发布通道（如 stable）"),
            c("包格式（web_bundle/nsh_package 等）"),
            c("版本号"),
            c("递增构建号"),
            c("要求的最低底座版本"),
            c("资产内容 SHA-256 摘要"),
            c("资产字节大小"),
            c("资产文件名"),
            c("签名使用的发布密钥 ID"),
            c("发布说明"),
            c("多语言发布说明 JSON"),
            c("创建时刻，Unix 毫秒 UTC"),
            table_comment(dialect, "热更新包发布：按应用与通道登记热更新包版本元数据")
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {} (\
                {id_col}{}, \
                app_id VARCHAR(128) NOT NULL{}, \
                channel VARCHAR(64) NOT NULL{}, \
                version VARCHAR(64) NOT NULL{}, \
                build BIGINT NOT NULL{}, \
                notes {text_col} NULL{}, \
                localized_notes_json {text_col} NOT NULL{}, \
                platforms_json {text_col} NOT NULL{}, \
                created_at_ms BIGINT NOT NULL{}\
                {runtime_inline}\
            ){options}{}",
            tables.runtimes,
            c("发布记录 ID（雪花编号）"),
            c("应用标识"),
            c("发布通道（如 stable）"),
            c("底座版本号"),
            c("递增构建号"),
            c("发布说明"),
            c("多语言发布说明 JSON"),
            c("支持的平台清单 JSON"),
            c("创建时刻，Unix 毫秒 UTC"),
            table_comment(dialect, "原生底座发布：按应用与通道登记底座版本与平台支持")
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {} (\
                {id_col}{}, \
                app_id VARCHAR(128) NOT NULL{}, \
                channel VARCHAR(64) NOT NULL{}, \
                pack_id VARCHAR(128) NOT NULL{}, \
                version VARCHAR(64) NOT NULL{}, \
                build BIGINT NOT NULL{}, \
                min_shell_build BIGINT NOT NULL{}, \
                sha256 VARCHAR(64) NOT NULL{}, \
                size_bytes BIGINT NOT NULL{}, \
                file_name VARCHAR(191) NOT NULL{}, \
                release_key_id VARCHAR(128) NULL{}, \
                entry VARCHAR(256) NULL{}, \
                permissions_json {text_col} NOT NULL{}, \
                notes {text_col} NULL{}, \
                created_at_ms BIGINT NOT NULL{}\
                {pack_inline}\
            ){options}{}",
            tables.packs,
            c("发布记录 ID（雪花编号）"),
            c("应用标识"),
            c("发布通道（如 stable）"),
            c("分包标识"),
            c("分包版本号"),
            c("递增构建号"),
            c("要求的最低底座构建号"),
            c("资产内容 SHA-256 摘要"),
            c("资产字节大小"),
            c("资产文件名"),
            c("签名使用的发布密钥 ID"),
            c("分包入口文件"),
            c("所需权限清单 JSON"),
            c("发布说明"),
            c("创建时刻，Unix 毫秒 UTC"),
            table_comment(dialect, "按需分包发布：登记子应用或资源分包版本元数据")
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {} (\
                app_id VARCHAR(128) NOT NULL PRIMARY KEY{}, \
                sequence BIGINT NOT NULL{}, \
                revoked_keys_json {text_col} NOT NULL{}, \
                revoked_packages_json {text_col} NOT NULL{}, \
                revoked_packs_json {text_col} NOT NULL{}, \
                updated_at_ms BIGINT NOT NULL{}\
            ){options}{}",
            tables.revocations,
            c("应用标识，主键"),
            c("吊销列表版本序号，单调递增"),
            c("已吊销签名密钥 ID 列表 JSON"),
            c("已吊销包版本列表 JSON"),
            c("已吊销分包版本列表 JSON"),
            c("最近更新时刻，Unix 毫秒 UTC"),
            table_comment(dialect, "签名吊销列表：每个应用维护已吊销的密钥与包版本")
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {} (\
                app_id VARCHAR(128) NOT NULL{}, \
                channel VARCHAR(64) NOT NULL{}, \
                file_name VARCHAR(191) NOT NULL{}, \
                payload {blob_col} NOT NULL{}, \
                PRIMARY KEY (app_id, channel, file_name)\
            ){options}{}",
            tables.blobs,
            c("应用标识"),
            c("发布通道"),
            c("资产文件名"),
            c("资产原始字节"),
            table_comment(dialect, "发布资产：按应用、通道与文件名存放二进制内容")
        ),
    ];

    if !mysql {
        stmts.push(format!(
            "CREATE UNIQUE INDEX IF NOT EXISTS {idx_bundle} ON {} (app_id, channel, build)",
            tables.bundles
        ));
        stmts.push(format!(
            "CREATE UNIQUE INDEX IF NOT EXISTS {idx_runtime} ON {} (app_id, channel, build)",
            tables.runtimes
        ));
        stmts.push(format!(
            "CREATE UNIQUE INDEX IF NOT EXISTS {idx_pack} ON {} (app_id, channel, pack_id, build)",
            tables.packs
        ));
    }
    stmts
}

/// 幂等建表并在存在旧版 `kxed_nsh_*` 表结构时按需补齐 `bundle_format` 与 `revoked_packs_json` 列。
pub(crate) async fn ensure_schema_with_dialect<C: ConnectionTrait>(
    conn: &C,
    dialect: SqlDialect,
    tables: &DeliveryTables,
) -> Result<(), DbErr> {
    let stmts = create_statements(dialect, tables);
    execute_statements(conn, &stmts).await?;
    ensure_column_exists(
        conn,
        dialect,
        &tables.bundles,
        "bundle_format",
        "VARCHAR(32) NOT NULL DEFAULT 'nsh_package'",
    )
    .await?;
    let rev_packs_def = if dialect.is_mysql_family() {
        "MEDIUMTEXT NULL"
    } else {
        "TEXT NOT NULL DEFAULT '[]'"
    };
    ensure_column_exists(
        conn,
        dialect,
        &tables.revocations,
        "revoked_packs_json",
        rev_packs_def,
    )
    .await?;
    ensure_comments(conn, dialect, tables).await
}

async fn ensure_column_exists<C: ConnectionTrait>(
    conn: &C,
    dialect: SqlDialect,
    table: &str,
    column: &str,
    col_def: &str,
) -> Result<(), DbErr> {
    match dialect {
        SqlDialect::Postgres => {
            let sql = format!("ALTER TABLE {table} ADD COLUMN IF NOT EXISTS {column} {col_def}");
            conn.execute_unprepared(&sql).await?;
        }
        SqlDialect::Sqlite => {
            let rows = conn
                .query_all_raw(Statement::from_string(
                    DbBackend::Sqlite,
                    format!("PRAGMA table_info({table})"),
                ))
                .await?;
            let exists = rows.iter().any(|row| {
                row.try_get_by_index::<String>(1)
                    .is_ok_and(|name| name == column)
            });
            if !exists {
                conn.execute_unprepared(&format!(
                    "ALTER TABLE {table} ADD COLUMN {column} {col_def}"
                ))
                .await?;
            }
        }
        SqlDialect::MySql | SqlDialect::TiDb => {
            let row = conn
                .query_one_raw(statement(
                    DbBackend::MySql,
                    "SELECT COUNT(*) FROM information_schema.columns WHERE table_schema = DATABASE() AND table_name = ? AND column_name = ?",
                    vec![Value::from(table.to_owned()), Value::from(column.to_owned())],
                ))
                .await?;
            let count = row
                .and_then(|r| r.try_get_by_index::<i64>(0).ok())
                .unwrap_or(0);
            if count == 0 {
                conn.execute_unprepared(&format!(
                    "ALTER TABLE {table} ADD COLUMN {column} {col_def}"
                ))
                .await?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::create_statements;
    use crate::delivery::DeliveryTables;
    use crate::seaorm::SqlDialect;

    #[test]
    fn snowflake_primary_keys_carry_inline_comments_on_mysql_and_tidb() {
        let tables = DeliveryTables::default();
        for dialect in [SqlDialect::MySql, SqlDialect::TiDb] {
            let stmts = create_statements(dialect, &tables);
            for index in 0..3 {
                assert!(
                    stmts[index].contains(
                        "id BIGINT NOT NULL PRIMARY KEY COMMENT '发布记录 ID（雪花编号）'"
                    ),
                    "{dialect:?} stmt[{index}]: {}",
                    stmts[index]
                );
            }
        }
        for dialect in [SqlDialect::Postgres, SqlDialect::Sqlite] {
            let stmts = create_statements(dialect, &tables);
            for index in 0..3 {
                assert!(stmts[index].contains("id BIGINT NOT NULL PRIMARY KEY,"));
                assert!(!stmts[index].contains("COMMENT '"));
            }
        }
    }
}
