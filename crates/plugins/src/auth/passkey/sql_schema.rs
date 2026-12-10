use super::{PasskeyStoreError, PasskeyTables};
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

    Ok(())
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
