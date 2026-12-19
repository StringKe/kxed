use super::{PasskeyStoreError, PasskeyTables};
use crate::seaorm::sql::comments::{self, CommentedColumn, CommentedIndex, TableComments};
use crate::seaorm::{dialect, SqlDialect};
use sea_orm::sea_query::{Alias, ColumnDef, Index, Table};
use sea_orm::{ConnectionTrait, DatabaseConnection};

pub(super) async fn ensure_passkey_schema(
    database: &DatabaseConnection,
    tables: &PasskeyTables,
) -> Result<(), PasskeyStoreError> {
    tables
        .validate()
        .map_err(|_| PasskeyStoreError::InvalidInput)?;
    let sql_dialect = dialect(database).await.map_err(unavailable)?;
    let table = Alias::new(&tables.passkeys);

    let create_table = Table::create()
        .table(table.clone())
        .if_not_exists()
        .col(
            ColumnDef::new(Alias::new("id"))
                .big_integer()
                .not_null()
                .primary_key(),
        )
        .col(
            ColumnDef::new(Alias::new("subject"))
                .string_len(255)
                .not_null(),
        )
        .col(
            ColumnDef::new(Alias::new("credential_id_hash"))
                .char_len(64)
                .not_null(),
        )
        .col(
            ColumnDef::new(Alias::new("credential_id_b64"))
                .string_len(1400)
                .not_null(),
        )
        .col(ColumnDef::new(Alias::new("passkey_json")).text().not_null())
        .col(
            ColumnDef::new(Alias::new("name"))
                .string_len(128)
                .not_null(),
        )
        .col(ColumnDef::new(Alias::new("transports")).text().not_null())
        .col(
            ColumnDef::new(Alias::new("sign_count"))
                .big_integer()
                .not_null()
                .default(0),
        )
        .col(
            ColumnDef::new(Alias::new("created_at"))
                .big_integer()
                .not_null(),
        )
        .col(
            ColumnDef::new(Alias::new("last_used_at"))
                .big_integer()
                .null(),
        )
        .to_owned();

    database.execute(&create_table).await.map_err(unavailable)?;

    let subject_idx_name = tables.subject_index();
    let cred_idx_name = tables.credential_hash_index();

    let subject_idx = Index::create()
        .if_not_exists()
        .name(&subject_idx_name)
        .table(table.clone())
        .col(Alias::new("subject"))
        .col(Alias::new("created_at"))
        .to_owned();
    exec_index_idempotent(database, sql_dialect, &subject_idx).await?;

    let cred_idx = Index::create()
        .if_not_exists()
        .unique()
        .name(&cred_idx_name)
        .table(table)
        .col(Alias::new("credential_id_hash"))
        .to_owned();
    exec_index_idempotent(database, sql_dialect, &cred_idx).await?;
    ensure_comments(database, sql_dialect, tables).await?;
    Ok(())
}

async fn ensure_comments(
    database: &DatabaseConnection,
    sql_dialect: SqlDialect,
    tables: &PasskeyTables,
) -> Result<(), PasskeyStoreError> {
    if !sql_dialect.is_mysql_family() {
        return Ok(());
    }
    let col = |name: &'static str, definition: &str, comment: &'static str| CommentedColumn {
        name,
        definition: definition.into(),
        comment,
    };
    let spec = TableComments {
        table: &tables.passkeys,
        comment: "Passkey 凭据：每个已绑定的 WebAuthn 凭据一行",
        columns: vec![
            col("id", "BIGINT NOT NULL", "Passkey 记录 ID（雪花编号），主键"),
            col("subject", "VARCHAR(255) NOT NULL", "绑定账户主体标识"),
            col(
                "credential_id_hash",
                "CHAR(64) NOT NULL",
                "凭据 ID 的 SHA-256 十六进制摘要",
            ),
            col(
                "credential_id_b64",
                "VARCHAR(1400) NOT NULL",
                "凭据 ID 的 Base64 编码",
            ),
            col("passkey_json", "TEXT NOT NULL", "凭据公钥与注册信息 JSON"),
            col("name", "VARCHAR(128) NOT NULL", "用户为凭据起的名称"),
            col("transports", "TEXT NOT NULL", "支持的传输方式列表"),
            col(
                "sign_count",
                "BIGINT NOT NULL DEFAULT 0",
                "签名计数器，用于检测凭据克隆",
            ),
            col("created_at", "BIGINT NOT NULL", "创建时刻，Unix 秒 UTC"),
            col(
                "last_used_at",
                "BIGINT NULL",
                "最近使用时刻，Unix 秒 UTC，NULL 表示尚未使用",
            ),
        ],
        indexes: vec![
            CommentedIndex {
                name: tables.subject_index(),
                unique: false,
                columns: "subject, created_at",
                comment: "按账户查询已绑定的 Passkey",
            },
            CommentedIndex {
                name: tables.credential_hash_index(),
                unique: true,
                columns: "credential_id_hash",
                comment: "凭据 ID 哈希唯一，认证时按它查凭据",
            },
        ],
    };
    comments::ensure(database, sql_dialect, &spec)
        .await
        .map_err(unavailable)
}

async fn exec_index_idempotent(
    database: &DatabaseConnection,
    sql_dialect: SqlDialect,
    index: &sea_orm::sea_query::IndexCreateStatement,
) -> Result<(), PasskeyStoreError> {
    match database.execute(index).await {
        Ok(_) => Ok(()),
        Err(err) => {
            if matches!(sql_dialect, SqlDialect::MySql | SqlDialect::TiDb) {
                let text = err.to_string().to_lowercase();
                if text.contains("duplicate key name") || text.contains("1061") {
                    return Ok(());
                }
            }
            Err(unavailable(err))
        }
    }
}

fn unavailable(err: impl std::fmt::Display) -> PasskeyStoreError {
    PasskeyStoreError::unavailable(err.to_string())
}
