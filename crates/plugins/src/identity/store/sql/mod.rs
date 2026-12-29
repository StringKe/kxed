//! SQL 统一身份存储后端（支持 TiDB / MySQL 8 / PostgreSQL / SQLite，显式列投影零 `SELECT *`）。

mod codec;
mod codec_extra;
mod comments;
mod comments_core_more;
mod comments_optional;
pub mod credentials;
pub mod ddl;
mod ddl_common;
mod ddl_optional;
mod error;
mod extra;
mod identities;
pub mod migration;
mod sessions;
mod sessions_revoke;
mod store_impl;
mod tenancy;
mod tenancy_invitations;
mod tenancy_memberships;
mod users;
mod users_batch;

#[cfg(test)]
mod tests;

pub use ddl::{IdentitySchemaOptions, create_statements};
#[cfg(feature = "seaorm-migration")]
pub use migration::identity_migrations;

use super::IdentityTables;
use crate::identity::error::IdentityError;
use crate::seaorm::sql::begin_cancel_safe;
use sea_orm::{ConnectionTrait, DatabaseConnection, DatabaseTransaction, Statement};

/// SQL 身份存储（支持 TiDB / MySQL 8 / PostgreSQL / SQLite），同时实现 `IdentityStore` 与 `TenancyStore`。
#[derive(Clone)]
pub struct SqlIdentityStore {
    pub(super) db: DatabaseConnection,
    pub(super) tables: IdentityTables,
}

impl std::fmt::Debug for SqlIdentityStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SqlIdentityStore")
            .field("tables", &self.tables)
            .finish()
    }
}

impl SqlIdentityStore {
    pub fn new(db: DatabaseConnection, tables: IdentityTables) -> Self {
        Self { db, tables }
    }

    pub fn db(&self) -> &DatabaseConnection {
        &self.db
    }

    pub fn tables(&self) -> &IdentityTables {
        &self.tables
    }

    /// 跨 TiDB / MySQL / PostgreSQL / SQLite 幂等建表、建索引并补齐中文注释。
    pub async fn ensure_schema(&self, opts: &IdentitySchemaOptions) -> Result<(), IdentityError> {
        migration::ensure_schema_on(&self.db, &self.tables, opts).await
    }

    pub(super) async fn begin_tx(&self) -> Result<DatabaseTransaction, IdentityError> {
        begin_cancel_safe(&self.db, error::map_unavailable, || {
            IdentityError::unavailable("transaction begin cancelled")
        })
        .await
    }

    pub(super) async fn ping_db(&self) -> Result<(), IdentityError> {
        let backend = self.db.get_database_backend();
        self.db
            .query_one_raw(Statement::from_string(backend, "SELECT 1".to_owned()))
            .await
            .map_err(error::map_unavailable)?;
        Ok(())
    }

    pub(super) async fn exec_register_account_tx(
        &self,
        user: crate::identity::model::User,
        identity: crate::identity::model::UserIdentity,
        credential: Option<crate::identity::model::UserCredential>,
    ) -> Result<
        (
            crate::identity::model::User,
            crate::identity::model::UserIdentity,
        ),
        IdentityError,
    > {
        let tx = self.begin_tx().await?;
        let saved_user = self.insert_user_in_tx(&tx, user).await?;
        let saved_id = self.insert_identity_in_tx(&tx, identity).await?;
        if let Some(cred) = credential {
            self.insert_credential_in_tx(&tx, cred).await?;
        }
        tx.commit()
            .await
            .map_err(|err| error::map_db_err(err, &self.tables))?;
        Ok((saved_user, saved_id))
    }

    pub(super) async fn exec_revoke_realm_tx(
        &self,
        realm_id: &str,
        before: crate::identity::compat::UtcTimestamp,
        reason: &str,
        actor: &crate::identity::compat::AuditActorStamp,
    ) -> Result<u64, IdentityError> {
        let tx = self.begin_tx().await?;
        let affected = self
            .revoke_realm_all_before_on(&tx, realm_id, before, reason, actor)
            .await?;
        tx.commit().await.map_err(error::map_unavailable)?;
        Ok(affected)
    }

    pub(super) async fn exec_purge_guests_tx(
        &self,
        realm_id: &str,
        created_before: crate::identity::compat::UtcTimestamp,
        batch_size: u64,
    ) -> Result<u64, IdentityError> {
        let tx = self.begin_tx().await?;
        let deleted = self
            .purge_expired_guests_on(&tx, realm_id, created_before, batch_size)
            .await?;
        tx.commit().await.map_err(error::map_unavailable)?;
        Ok(deleted)
    }

    pub(super) async fn exec_purge_sessions_tx(
        &self,
        expired_before: crate::identity::compat::UtcTimestamp,
        revoked_before: crate::identity::compat::UtcTimestamp,
        batch_size: u64,
    ) -> Result<u64, IdentityError> {
        let tx = self.begin_tx().await?;
        let deleted = self
            .purge_expired_sessions_on(&tx, expired_before, revoked_before, batch_size)
            .await?;
        tx.commit().await.map_err(error::map_unavailable)?;
        Ok(deleted)
    }
}
