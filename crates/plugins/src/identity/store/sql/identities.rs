//! `SqlIdentityStore` 识别标识表（`<p>_user_identities`）显式列投影 CRUD 与三把唯一锁操作。

use super::SqlIdentityStore;
use super::codec::{bool_val, decode_identity, opt_ts_val, ts_val};
use super::error::{map_db_err, map_unavailable};
use crate::identity::error::IdentityError;
use crate::identity::model::{IdentityStatus, IdentityType, UserIdentity};
use crate::seaorm::sql::{placeholders, statement};
use sea_orm::{ConnectionTrait, DatabaseTransaction, Value};

pub(super) const IDENTITIES_COLS: &str = "id, user_id, scope_key, identity_type, \
    identifier_key, identifier_raw, erased_hash, erased_lock_hash, is_primary, verified_at, \
    verified_source, status, unbound_at, active_slot_key, meta_json, created_at, created_by_id, \
    created_by_type, updated_at, updated_by_id, updated_by_type, deleted_at, deleted_by_id, \
    deleted_by_type";

impl SqlIdentityStore {
    /// 在外部事务内插入识别标识（执行三把唯一锁：`uk_uid_scope_type_key` 冲突返回 `IdentityAlreadyBound`）。
    pub async fn insert_identity_in_tx(
        &self,
        tx: &DatabaseTransaction,
        identity: UserIdentity,
    ) -> Result<UserIdentity, IdentityError> {
        self.insert_identity_on(tx, identity).await
    }

    /// 在外部事务内更新识别标识（解绑、换绑、匿名化、释放冷静期锁或恢复原行）。
    pub async fn update_identity_in_tx(
        &self,
        tx: &DatabaseTransaction,
        identity: UserIdentity,
    ) -> Result<UserIdentity, IdentityError> {
        self.update_identity_on(tx, identity).await
    }

    /// 在外部事务内按 `(scope_key, identity_type, identifier_key)` 精确查询标识。
    pub async fn find_identity_by_key_in_tx(
        &self,
        tx: &DatabaseTransaction,
        scope_key: &str,
        identity_type: &IdentityType,
        identifier_key: &str,
    ) -> Result<Option<UserIdentity>, IdentityError> {
        self.find_identity_by_key_on(tx, scope_key, identity_type, identifier_key)
            .await
    }

    /// 在外部事务内列出主体的识别标识。
    pub async fn list_identities_by_user_in_tx(
        &self,
        tx: &DatabaseTransaction,
        user_id: i64,
        status: Option<IdentityStatus>,
    ) -> Result<Vec<UserIdentity>, IdentityError> {
        self.list_identities_by_user_on(tx, user_id, status).await
    }

    pub(super) async fn insert_identity_on(
        &self,
        conn: &impl ConnectionTrait,
        identity: UserIdentity,
    ) -> Result<UserIdentity, IdentityError> {
        let backend = conn.get_database_backend();
        let sql = format!(
            "INSERT INTO {} ({IDENTITIES_COLS}) VALUES ({})",
            self.tables.user_identities,
            placeholders(24)
        );
        let vals: Vec<Value> = vec![
            identity.id.into(),
            identity.user_id.into(),
            identity.scope_key.clone().into(),
            identity.identity_type.as_db_str().into(),
            identity.identifier_key.clone().into(),
            identity.identifier_raw.clone().into(),
            identity.erased_hash.clone().into(),
            identity.erased_lock_hash.clone().into(),
            bool_val(backend, identity.is_primary),
            opt_ts_val(backend, identity.verified_at),
            identity.verified_source.clone().into(),
            identity.status.as_str().into(),
            opt_ts_val(backend, identity.unbound_at),
            identity.active_slot_key.clone().into(),
            identity.meta_json.clone().into(),
            ts_val(backend, identity.created_at),
            identity.created_by_id.into(),
            identity.created_by_type.clone().into(),
            ts_val(backend, identity.updated_at),
            identity.updated_by_id.into(),
            identity.updated_by_type.clone().into(),
            opt_ts_val(backend, identity.deleted_at),
            identity.deleted_by_id.into(),
            identity.deleted_by_type.clone().into(),
        ];
        conn.execute_raw(statement(backend, &sql, vals))
            .await
            .map_err(|err| map_db_err(err, &self.tables))?;
        Ok(identity)
    }

    pub(super) async fn update_identity_on(
        &self,
        conn: &impl ConnectionTrait,
        identity: UserIdentity,
    ) -> Result<UserIdentity, IdentityError> {
        let backend = conn.get_database_backend();
        let sql = format!(
            "UPDATE {} SET user_id = ?, scope_key = ?, identity_type = ?, identifier_key = ?, \
             identifier_raw = ?, erased_hash = ?, erased_lock_hash = ?, is_primary = ?, \
             verified_at = ?, verified_source = ?, status = ?, unbound_at = ?, \
             active_slot_key = ?, meta_json = ?, updated_at = ?, updated_by_id = ?, \
             updated_by_type = ?, deleted_at = ?, deleted_by_id = ?, deleted_by_type = ? \
             WHERE id = ?",
            self.tables.user_identities
        );
        let vals: Vec<Value> = vec![
            identity.user_id.into(),
            identity.scope_key.clone().into(),
            identity.identity_type.as_db_str().into(),
            identity.identifier_key.clone().into(),
            identity.identifier_raw.clone().into(),
            identity.erased_hash.clone().into(),
            identity.erased_lock_hash.clone().into(),
            bool_val(backend, identity.is_primary),
            opt_ts_val(backend, identity.verified_at),
            identity.verified_source.clone().into(),
            identity.status.as_str().into(),
            opt_ts_val(backend, identity.unbound_at),
            identity.active_slot_key.clone().into(),
            identity.meta_json.clone().into(),
            ts_val(backend, identity.updated_at),
            identity.updated_by_id.into(),
            identity.updated_by_type.clone().into(),
            opt_ts_val(backend, identity.deleted_at),
            identity.deleted_by_id.into(),
            identity.deleted_by_type.clone().into(),
            identity.id.into(),
        ];
        let res = conn
            .execute_raw(statement(backend, &sql, vals))
            .await
            .map_err(|err| map_db_err(err, &self.tables))?;
        if res.rows_affected() == 0 {
            return Err(IdentityError::NotFound("identity not found".to_owned()));
        }
        Ok(identity)
    }

    pub(super) async fn find_identity_by_key_on(
        &self,
        conn: &impl ConnectionTrait,
        scope_key: &str,
        identity_type: &IdentityType,
        identifier_key: &str,
    ) -> Result<Option<UserIdentity>, IdentityError> {
        let backend = conn.get_database_backend();
        let sql = format!(
            "SELECT {IDENTITIES_COLS} FROM {} \
             WHERE scope_key = ? AND identity_type = ? AND identifier_key = ?",
            self.tables.user_identities
        );
        let row = conn
            .query_one_raw(statement(
                backend,
                &sql,
                vec![
                    scope_key.into(),
                    identity_type.as_db_str().into(),
                    identifier_key.into(),
                ],
            ))
            .await
            .map_err(map_unavailable)?;
        row.as_ref().map(decode_identity).transpose()
    }

    pub(super) async fn find_identities_by_erased_hashes_on(
        &self,
        conn: &impl ConnectionTrait,
        scope_key: &str,
        identity_type: &IdentityType,
        candidate_hashes: &[String],
    ) -> Result<Vec<UserIdentity>, IdentityError> {
        if candidate_hashes.is_empty() {
            return Ok(Vec::new());
        }
        let backend = conn.get_database_backend();
        let in_list = placeholders(candidate_hashes.len());
        let sql = format!(
            "SELECT {IDENTITIES_COLS} FROM {} \
             WHERE scope_key = ? AND identity_type = ? \
             AND (erased_lock_hash IN ({in_list}) OR erased_hash IN ({in_list})) \
             ORDER BY id ASC",
            self.tables.user_identities
        );
        let mut vals: Vec<Value> = Vec::with_capacity(2 + candidate_hashes.len() * 2);
        vals.push(scope_key.into());
        vals.push(identity_type.as_db_str().into());
        for h in candidate_hashes {
            vals.push(h.clone().into());
        }
        for h in candidate_hashes {
            vals.push(h.clone().into());
        }
        let rows = conn
            .query_all_raw(statement(backend, &sql, vals))
            .await
            .map_err(map_unavailable)?;
        rows.iter().map(decode_identity).collect()
    }

    pub(super) async fn list_identities_by_user_on(
        &self,
        conn: &impl ConnectionTrait,
        user_id: i64,
        status: Option<IdentityStatus>,
    ) -> Result<Vec<UserIdentity>, IdentityError> {
        let backend = conn.get_database_backend();
        let mut vals: Vec<Value> = vec![user_id.into()];
        let status_clause = if let Some(st) = status {
            vals.push(st.as_str().into());
            " AND status = ?"
        } else {
            ""
        };
        let sql = format!(
            "SELECT {IDENTITIES_COLS} FROM {} WHERE user_id = ?{status_clause} ORDER BY id ASC",
            self.tables.user_identities
        );
        let rows = conn
            .query_all_raw(statement(backend, &sql, vals))
            .await
            .map_err(map_unavailable)?;
        rows.iter().map(decode_identity).collect()
    }
}
