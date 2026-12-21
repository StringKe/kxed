//! `SqlIdentityStore` 主体表（`<p>_users`）显式列投影基础 CRUD 与乐观锁更新。

use super::codec::{decode_user, opt_ts_val, row_count, ts_val};
use super::error::{map_db_err, map_unavailable};
use super::SqlIdentityStore;
use crate::identity::error::IdentityError;
use crate::identity::model::{User, UserStatus};
use crate::seaorm::sql::{placeholders, statement};
use sea_orm::{ConnectionTrait, DatabaseTransaction, Value};

pub(super) const USERS_COLS: &str = "id, realm_id, public_id, kind, status, status_reason, \
    merged_into_user_id, security_stamp, revoked_before_at, preferred_locale, timezone, \
    erased_at, lock_version, created_at, created_by_id, created_by_type, updated_at, \
    updated_by_id, updated_by_type, deleted_at, deleted_by_id, deleted_by_type";

impl SqlIdentityStore {
    /// 在外部事务内插入新主体（校验 `uk_users_realm_public_id` 唯一）。
    pub async fn insert_user_in_tx(
        &self,
        tx: &DatabaseTransaction,
        user: User,
    ) -> Result<User, IdentityError> {
        self.insert_user_on(tx, user).await
    }

    /// 在外部事务内按主键查询主体。
    pub async fn find_user_by_id_in_tx(
        &self,
        tx: &DatabaseTransaction,
        user_id: i64,
    ) -> Result<Option<User>, IdentityError> {
        self.find_user_by_id_on(tx, user_id).await
    }

    /// 在外部事务内按 `(realm_id, public_id)` 查询主体。
    pub async fn find_user_by_public_id_in_tx(
        &self,
        tx: &DatabaseTransaction,
        realm_id: &str,
        public_id: &str,
    ) -> Result<Option<User>, IdentityError> {
        self.find_user_by_public_id_on(tx, realm_id, public_id)
            .await
    }

    /// 在外部事务内更新主体（校验乐观锁 `lock_version` 并自增 1）。
    pub async fn update_user_in_tx(
        &self,
        tx: &DatabaseTransaction,
        user: User,
    ) -> Result<User, IdentityError> {
        self.update_user_on(tx, user).await
    }

    pub(super) async fn insert_user_on(
        &self,
        conn: &impl ConnectionTrait,
        user: User,
    ) -> Result<User, IdentityError> {
        let backend = conn.get_database_backend();
        let sql = format!(
            "INSERT INTO {} ({USERS_COLS}) VALUES ({})",
            self.tables.users,
            placeholders(22)
        );
        let vals: Vec<Value> = vec![
            user.id.into(),
            user.realm_id.clone().into(),
            user.public_id.clone().into(),
            user.kind.as_str().into(),
            user.status.as_str().into(),
            user.status_reason.clone().into(),
            user.merged_into_user_id.into(),
            user.security_stamp.clone().into(),
            opt_ts_val(backend, user.revoked_before_at),
            user.preferred_locale.clone().into(),
            user.timezone.clone().into(),
            opt_ts_val(backend, user.erased_at),
            user.lock_version.into(),
            ts_val(backend, user.created_at),
            user.created_by_id.into(),
            user.created_by_type.clone().into(),
            ts_val(backend, user.updated_at),
            user.updated_by_id.into(),
            user.updated_by_type.clone().into(),
            opt_ts_val(backend, user.deleted_at),
            user.deleted_by_id.into(),
            user.deleted_by_type.clone().into(),
        ];
        conn.execute_raw(statement(backend, &sql, vals))
            .await
            .map_err(|err| map_db_err(err, &self.tables))?;
        Ok(user)
    }

    pub(super) async fn find_user_by_id_on(
        &self,
        conn: &impl ConnectionTrait,
        user_id: i64,
    ) -> Result<Option<User>, IdentityError> {
        let backend = conn.get_database_backend();
        let sql = format!(
            "SELECT {USERS_COLS} FROM {} WHERE id = ?",
            self.tables.users
        );
        let row = conn
            .query_one_raw(statement(backend, &sql, vec![user_id.into()]))
            .await
            .map_err(map_unavailable)?;
        row.as_ref().map(decode_user).transpose()
    }

    pub(super) async fn find_user_by_public_id_on(
        &self,
        conn: &impl ConnectionTrait,
        realm_id: &str,
        public_id: &str,
    ) -> Result<Option<User>, IdentityError> {
        let backend = conn.get_database_backend();
        let sql = format!(
            "SELECT {USERS_COLS} FROM {} WHERE realm_id = ? AND public_id = ?",
            self.tables.users
        );
        let row = conn
            .query_one_raw(statement(
                backend,
                &sql,
                vec![realm_id.into(), public_id.into()],
            ))
            .await
            .map_err(map_unavailable)?;
        row.as_ref().map(decode_user).transpose()
    }

    pub(super) async fn update_user_on(
        &self,
        conn: &impl ConnectionTrait,
        mut user: User,
    ) -> Result<User, IdentityError> {
        let backend = conn.get_database_backend();
        let sql = format!(
            "UPDATE {} SET realm_id = ?, public_id = ?, kind = ?, status = ?, \
             status_reason = ?, merged_into_user_id = ?, security_stamp = ?, \
             revoked_before_at = ?, preferred_locale = ?, timezone = ?, erased_at = ?, \
             lock_version = lock_version + 1, updated_at = ?, updated_by_id = ?, \
             updated_by_type = ?, deleted_at = ?, deleted_by_id = ?, deleted_by_type = ? \
             WHERE id = ? AND lock_version = ?",
            self.tables.users
        );
        let vals: Vec<Value> = vec![
            user.realm_id.clone().into(),
            user.public_id.clone().into(),
            user.kind.as_str().into(),
            user.status.as_str().into(),
            user.status_reason.clone().into(),
            user.merged_into_user_id.into(),
            user.security_stamp.clone().into(),
            opt_ts_val(backend, user.revoked_before_at),
            user.preferred_locale.clone().into(),
            user.timezone.clone().into(),
            opt_ts_val(backend, user.erased_at),
            ts_val(backend, user.updated_at),
            user.updated_by_id.into(),
            user.updated_by_type.clone().into(),
            opt_ts_val(backend, user.deleted_at),
            user.deleted_by_id.into(),
            user.deleted_by_type.clone().into(),
            user.id.into(),
            user.lock_version.into(),
        ];
        let res = conn
            .execute_raw(statement(backend, &sql, vals))
            .await
            .map_err(|err| map_db_err(err, &self.tables))?;
        if res.rows_affected() == 0 {
            let exists_sql = format!("SELECT id FROM {} WHERE id = ?", self.tables.users);
            let exists = conn
                .query_one_raw(statement(backend, &exists_sql, vec![user.id.into()]))
                .await
                .map_err(map_unavailable)?
                .is_some();
            return if exists {
                Err(IdentityError::Conflict(
                    "user lock_version mismatch".to_owned(),
                ))
            } else {
                Err(IdentityError::NotFound("user not found".to_owned()))
            };
        }
        user.lock_version += 1;
        Ok(user)
    }

    pub(super) async fn count_users_by_status_on(
        &self,
        conn: &impl ConnectionTrait,
        realm_id: &str,
        status: UserStatus,
    ) -> Result<u64, IdentityError> {
        let backend = conn.get_database_backend();
        let sql = format!(
            "SELECT COUNT(*) FROM {} WHERE realm_id = ? AND status = ? AND deleted_at IS NULL",
            self.tables.users
        );
        let row = conn
            .query_one_raw(statement(
                backend,
                &sql,
                vec![realm_id.into(), status.as_str().into()],
            ))
            .await
            .map_err(map_unavailable)?;
        Ok(row.as_ref().map(row_count).transpose()?.unwrap_or(0))
    }
}
