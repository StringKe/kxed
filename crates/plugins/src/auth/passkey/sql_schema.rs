use super::{PasskeyStoreError, PasskeyTables};
use crate::seaorm::sql::comments::{
    self, CommentedColumn, CommentedIndex, TableComments, column_comment, table_comment,
};
use crate::seaorm::{SqlDialect, dialect};
use sea_orm::sea_query::{Alias, ColumnDef, Index, Table};
use sea_orm::{ConnectionTrait, DatabaseConnection};

const PASSKEYS_TABLE_COMMENT: &str = "Passkey 凭据：每个已绑定的 WebAuthn 凭据一行";
const SUBJECT_INDEX_COMMENT: &str = "按账户查询已绑定的 Passkey";
const CREDENTIAL_HASH_INDEX_COMMENT: &str = "凭据 ID 哈希唯一，认证时按它查凭据";

pub(super) async fn ensure_passkey_schema(
    database: &DatabaseConnection,
    tables: &PasskeyTables,
) -> Result<(), PasskeyStoreError> {
    tables
        .validate()
        .map_err(|_| PasskeyStoreError::InvalidInput)?;
    let sql_dialect = dialect(database).await.map_err(unavailable)?;
    if sql_dialect.is_mysql_family() {
        let ddl = mysql_create_table_ddl(sql_dialect, tables);
        database
            .execute_unprepared(&ddl)
            .await
            .map_err(unavailable)?;
        ensure_comments(database, sql_dialect, tables).await?;
        return Ok(());
    }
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
        comment: PASSKEYS_TABLE_COMMENT,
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
                comment: SUBJECT_INDEX_COMMENT,
            },
            CommentedIndex {
                name: tables.credential_hash_index(),
                unique: true,
                columns: "credential_id_hash",
                comment: CREDENTIAL_HASH_INDEX_COMMENT,
            },
        ],
    };
    comments::ensure(database, sql_dialect, &spec)
        .await
        .map_err(unavailable)
}

fn mysql_create_table_ddl(dialect: SqlDialect, tables: &PasskeyTables) -> String {
    let c = |text| column_comment(dialect, text);
    let table = &tables.passkeys;
    let subject_idx = tables.subject_index();
    let cred_idx = tables.credential_hash_index();
    let options = dialect.table_options();
    format!(
        "CREATE TABLE IF NOT EXISTS {table} (\
            id BIGINT NOT NULL PRIMARY KEY{}, \
            subject VARCHAR(255) NOT NULL{}, \
            credential_id_hash CHAR(64) NOT NULL{}, \
            credential_id_b64 VARCHAR(1400) NOT NULL{}, \
            passkey_json TEXT NOT NULL{}, \
            name VARCHAR(128) NOT NULL{}, \
            transports TEXT NOT NULL{}, \
            sign_count BIGINT NOT NULL DEFAULT 0{}, \
            created_at BIGINT NOT NULL{}, \
            last_used_at BIGINT NULL{}, \
            INDEX {subject_idx} (subject, created_at){}, \
            UNIQUE INDEX {cred_idx} (credential_id_hash){}\
        ){options}{}",
        c("Passkey 记录 ID（雪花编号），主键"),
        c("绑定账户主体标识"),
        c("凭据 ID 的 SHA-256 十六进制摘要"),
        c("凭据 ID 的 Base64 编码"),
        c("凭据公钥与注册信息 JSON"),
        c("用户为凭据起的名称"),
        c("支持的传输方式列表"),
        c("签名计数器，用于检测凭据克隆"),
        c("创建时刻，Unix 秒 UTC"),
        c("最近使用时刻，Unix 秒 UTC，NULL 表示尚未使用"),
        c(SUBJECT_INDEX_COMMENT),
        c(CREDENTIAL_HASH_INDEX_COMMENT),
        table_comment(dialect, PASSKEYS_TABLE_COMMENT),
    )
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
