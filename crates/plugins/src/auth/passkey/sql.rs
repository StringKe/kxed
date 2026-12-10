use super::{
    credential_id_hash, validate_credential, PasskeyCredential, PasskeyStore, PasskeyStoreError,
    PasskeyTables,
};
use crate::seaorm::{dialect, ErrorCause, SqlDialect};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use kxed_core::auth::BoxFuture;
use sea_orm::sea_query::{Alias, ColumnDef, Expr, ExprTrait, Index, Order, Query, Table};
use sea_orm::{
    ConnectionTrait, DatabaseConnection, DatabaseConnectionType, DbErr, QueryResult,
};

/// 可选默认 SQL [`PasskeyStore`] 实现（支持 SQLite / PostgreSQL / MySQL / TiDB）。
///
/// 零强制占表：仅当调用方显式构造并调用 [`Self::ensure_schema`] 时才建表。
#[derive(Clone)]
pub struct SqlPasskeyStore {
    database: DatabaseConnection,
    tables: PasskeyTables,
}

impl SqlPasskeyStore {
    /// 使用默认表名（`kxed_auth_passkeys`）构造存储句柄。
    pub fn new(database: DatabaseConnection) -> Result<Self, PasskeyStoreError> {
        Self::new_with_tables(database, PasskeyTables::default())
    }

    /// 使用自定义 [`PasskeyTables`] 构造存储句柄。
    pub fn new_with_tables(
        database: DatabaseConnection,
        tables: PasskeyTables,
    ) -> Result<Self, PasskeyStoreError> {
        tables
            .validate()
            .map_err(|_| PasskeyStoreError::InvalidInput)?;
        if matches!(database.inner, DatabaseConnectionType::Disconnected) {
            return Err(PasskeyStoreError::unavailable(
                "database connection is disconnected",
            ));
        }
        Ok(Self { database, tables })
    }

    pub fn tables(&self) -> &PasskeyTables {
        &self.tables
    }

    /// 跨 SQLite / PostgreSQL / MySQL / TiDB 幂等建表与建索引（无历史迁移包袱）。
    pub async fn ensure_schema(&self) -> Result<(), PasskeyStoreError> {
        self.tables
            .validate()
            .map_err(|_| PasskeyStoreError::InvalidInput)?;
        let sql_dialect = dialect(&self.database).await.map_err(unavailable)?;

        let create_table = Table::create()
            .table(self.table_alias())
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
            .col(
                ColumnDef::new(Alias::new("passkey_json"))
                    .text()
                    .not_null(),
            )
            .col(
                ColumnDef::new(Alias::new("name"))
                    .string_len(128)
                    .not_null(),
            )
            .col(
                ColumnDef::new(Alias::new("transports"))
                    .text()
                    .not_null(),
            )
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

        self.database
            .execute(&create_table)
            .await
            .map_err(unavailable)?;

        let subject_idx_name = self.tables.subject_index();
        let cred_idx_name = self.tables.credential_hash_index();

        let subject_idx = Index::create()
            .if_not_exists()
            .name(&subject_idx_name)
            .table(self.table_alias())
            .col(Alias::new("subject"))
            .col(Alias::new("created_at"))
            .to_owned();
        exec_index_idempotent(&self.database, sql_dialect, &subject_idx).await?;

        let cred_idx = Index::create()
            .if_not_exists()
            .unique()
            .name(&cred_idx_name)
            .table(self.table_alias())
            .col(Alias::new("credential_id_hash"))
            .to_owned();
        exec_index_idempotent(&self.database, sql_dialect, &cred_idx).await?;

        Ok(())
    }

    fn table_alias(&self) -> Alias {
        Alias::new(&self.tables.passkeys)
    }
}

impl PasskeyStore for SqlPasskeyStore {
    fn list_by_subject<'a>(
        &'a self,
        subject: &'a str,
    ) -> BoxFuture<'a, Result<Vec<PasskeyCredential>, PasskeyStoreError>> {
        Box::pin(async move {
            let query = Query::select()
                .from(self.table_alias())
                .columns([
                    Alias::new("id"),
                    Alias::new("subject"),
                    Alias::new("credential_id_b64"),
                    Alias::new("passkey_json"),
                    Alias::new("name"),
                    Alias::new("transports"),
                    Alias::new("sign_count"),
                    Alias::new("created_at"),
                    Alias::new("last_used_at"),
                ])
                .and_where(Expr::col(Alias::new("subject")).eq(subject))
                .order_by(Alias::new("created_at"), Order::Desc)
                .order_by(Alias::new("id"), Order::Desc)
                .to_owned();
            let rows = self.database.query_all(&query).await.map_err(unavailable)?;
            rows.into_iter().map(decode_row).collect()
        })
    }

    fn find_by_credential_id<'a>(
        &'a self,
        credential_id: &'a [u8],
    ) -> BoxFuture<'a, Result<Option<PasskeyCredential>, PasskeyStoreError>> {
        Box::pin(async move {
            let hash = credential_id_hash(credential_id);
            let query = Query::select()
                .from(self.table_alias())
                .columns([
                    Alias::new("id"),
                    Alias::new("subject"),
                    Alias::new("credential_id_b64"),
                    Alias::new("passkey_json"),
                    Alias::new("name"),
                    Alias::new("transports"),
                    Alias::new("sign_count"),
                    Alias::new("created_at"),
                    Alias::new("last_used_at"),
                ])
                .and_where(Expr::col(Alias::new("credential_id_hash")).eq(hash))
                .to_owned();
            let row = self.database.query_one(&query).await.map_err(unavailable)?;
            match row {
                Some(row) => {
                    let cred = decode_row(row)?;
                    if cred.credential_id.as_slice() == credential_id {
                        Ok(Some(cred))
                    } else {
                        Ok(None)
                    }
                }
                None => Ok(None),
            }
        })
    }

    fn save<'a>(
        &'a self,
        credential: PasskeyCredential,
    ) -> BoxFuture<'a, Result<(), PasskeyStoreError>> {
        Box::pin(async move {
            validate_credential(&credential)?;
            let hash = credential_id_hash(&credential.credential_id);
            let cred_b64 = URL_SAFE_NO_PAD.encode(&credential.credential_id);
            let transports_json = serde_json::to_string(&credential.transports)
                .map_err(|_| PasskeyStoreError::InvalidInput)?;
            let stmt = Query::insert()
                .into_table(self.table_alias())
                .columns([
                    Alias::new("id"),
                    Alias::new("subject"),
                    Alias::new("credential_id_hash"),
                    Alias::new("credential_id_b64"),
                    Alias::new("passkey_json"),
                    Alias::new("name"),
                    Alias::new("transports"),
                    Alias::new("sign_count"),
                    Alias::new("created_at"),
                    Alias::new("last_used_at"),
                ])
                .values_panic([
                    credential.id.into(),
                    credential.subject.into(),
                    hash.into(),
                    cred_b64.into(),
                    credential.passkey_json.into(),
                    credential.name.into(),
                    transports_json.into(),
                    i64::from(credential.sign_count).into(),
                    credential.created_at.into(),
                    credential.last_used_at.into(),
                ])
                .to_owned();
            match self.database.execute(&stmt).await {
                Ok(_) => Ok(()),
                Err(err) if is_unique_violation(&err) => {
                    Err(PasskeyStoreError::DuplicateCredential)
                }
                Err(err) => Err(unavailable(err)),
            }
        })
    }

    fn touch_used<'a>(
        &'a self,
        id: i64,
        sign_count: u32,
        passkey_json: &'a str,
        last_used_at: i64,
    ) -> BoxFuture<'a, Result<(), PasskeyStoreError>> {
        Box::pin(async move {
            if passkey_json.is_empty() {
                return Err(PasskeyStoreError::InvalidInput);
            }
            let stmt = Query::update()
                .table(self.table_alias())
                .values([
                    (Alias::new("sign_count"), i64::from(sign_count).into()),
                    (Alias::new("passkey_json"), passkey_json.into()),
                    (Alias::new("last_used_at"), Some(last_used_at).into()),
                ])
                .and_where(Expr::col(Alias::new("id")).eq(id))
                .to_owned();
            let res = self.database.execute(&stmt).await.map_err(unavailable)?;
            if res.rows_affected() == 0 {
                return Err(PasskeyStoreError::NotFound);
            }
            Ok(())
        })
    }

    fn delete<'a>(
        &'a self,
        id: i64,
        subject: &'a str,
    ) -> BoxFuture<'a, Result<bool, PasskeyStoreError>> {
        Box::pin(async move {
            let stmt = Query::delete()
                .from_table(self.table_alias())
                .and_where(Expr::col(Alias::new("id")).eq(id))
                .and_where(Expr::col(Alias::new("subject")).eq(subject))
                .to_owned();
            let res = self.database.execute(&stmt).await.map_err(unavailable)?;
            Ok(res.rows_affected() > 0)
        })
    }
}

async fn exec_index_idempotent(
    database: &DatabaseConnection,
    sql_dialect: SqlDialect,
    index: &sea_orm::sea_query::IndexCreateStatement,
) -> Result<(), PasskeyStoreError> {
    match database.execute(index).await {
        Ok(_) => Ok(()),
        Err(err) => {
            // MySQL 8 不支持 CREATE INDEX IF NOT EXISTS 语法，若索引已存在（Error 1061）视为幂等成功。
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

fn decode_row(row: QueryResult) -> Result<PasskeyCredential, PasskeyStoreError> {
    let id: i64 = row.try_get("", "id").map_err(corrupt)?;
    let subject: String = row.try_get("", "subject").map_err(corrupt)?;
    let cred_b64: String = row.try_get("", "credential_id_b64").map_err(corrupt)?;
    let credential_id = URL_SAFE_NO_PAD
        .decode(cred_b64.as_bytes())
        .map_err(|_| PasskeyStoreError::CorruptRecord)?;
    let passkey_json: String = row.try_get("", "passkey_json").map_err(corrupt)?;
    let name: String = row.try_get("", "name").map_err(corrupt)?;
    let transports_raw: String = row.try_get("", "transports").map_err(corrupt)?;
    let transports: Vec<String> =
        serde_json::from_str(&transports_raw).map_err(|_| PasskeyStoreError::CorruptRecord)?;
    let sign_count_raw: i64 = row.try_get("", "sign_count").map_err(corrupt)?;
    let sign_count = u32::try_from(sign_count_raw).map_err(|_| PasskeyStoreError::CorruptRecord)?;
    let created_at: i64 = row.try_get("", "created_at").map_err(corrupt)?;
    let last_used_at: Option<i64> = row.try_get("", "last_used_at").map_err(corrupt)?;
    Ok(PasskeyCredential {
        id,
        subject,
        credential_id,
        passkey_json,
        name,
        transports,
        sign_count,
        created_at,
        last_used_at,
    })
}

fn is_unique_violation(error: &DbErr) -> bool {
    let cause = ErrorCause::of(error);
    matches!(
        cause.code.as_deref(),
        Some("23505" | "23000" | "2067" | "1555")
    )
}

fn corrupt(_err: DbErr) -> PasskeyStoreError {
    PasskeyStoreError::CorruptRecord
}

fn unavailable(err: impl std::fmt::Display) -> PasskeyStoreError {
    PasskeyStoreError::unavailable(err.to_string())
}

#[cfg(all(test, feature = "auth-sqlite"))]
mod tests {
    use super::*;
    use sea_orm::Database;

    #[tokio::test]
    async fn sql_passkey_store_sqlite_roundtrip() {
        let db = Database::connect("sqlite::memory:").await.unwrap();
        let tables = PasskeyTables::with_prefix("demo").unwrap();
        let store = SqlPasskeyStore::new_with_tables(db, tables).unwrap();
        store.ensure_schema().await.unwrap();
        // 二次建表幂等
        store.ensure_schema().await.unwrap();

        let id = kxed_utils::id::next_id_i64();
        let cred = PasskeyCredential {
            id,
            subject: "user-42".to_owned(),
            credential_id: vec![1, 2, 3, 4, 5],
            passkey_json: r#"{"k":"v"}"#.to_owned(),
            name: "1Password".to_owned(),
            transports: vec!["internal".to_owned(), "hybrid".to_owned()],
            sign_count: 1,
            created_at: 1_700_000_000,
            last_used_at: None,
        };
        store.save(cred.clone()).await.unwrap();
        assert_eq!(
            store.save(cred.clone()).await,
            Err(PasskeyStoreError::DuplicateCredential)
        );

        let found = store.find_by_credential_id(&[1, 2, 3, 4, 5]).await.unwrap();
        assert_eq!(found, Some(cred));

        store
            .touch_used(id, 7, r#"{"k":"v2"}"#, 1_700_001_000)
            .await
            .unwrap();
        let list = store.list_by_subject("user-42").await.unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].sign_count, 7);
        assert_eq!(list[0].passkey_json, r#"{"k":"v2"}"#);
        assert_eq!(list[0].last_used_at, Some(1_700_001_000));

        assert!(!store.delete(id, "other-user").await.unwrap());
        assert!(store.delete(id, "user-42").await.unwrap());
        assert!(store.list_by_subject("user-42").await.unwrap().is_empty());
    }
}
