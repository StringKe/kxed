//! `SqlIdentityStore` 认证凭据表（`<p>_user_credentials`）显式列投影 CRUD 与 `lookup_hash` 硬不变量守护。

use super::codec::{bool_val, decode_credential, opt_ts_val, ts_val};
use super::error::{map_db_err, map_unavailable};
use super::SqlIdentityStore;
use crate::identity::compat::{AuditActorStamp, UtcTimestamp};
use crate::identity::error::IdentityError;
use crate::identity::model::{CredentialStatus, CredentialType, UserCredential};
use crate::seaorm::sql::{placeholders, statement};
use sea_orm::{ConnectionTrait, DatabaseTransaction, Value};

pub(super) const CREDENTIALS_COLS: &str = "id, user_id, credential_type, label, key_prefix, \
    secret_hash, secret_enc, public_data_json, status, is_must_rotate, active_singleton_key, \
    lookup_hash, last_used_at, expires_at, revoked_at, created_at, created_by_id, \
    created_by_type, updated_at, updated_by_id, updated_by_type, deleted_at, deleted_by_id, \
    deleted_by_type";

impl SqlIdentityStore {
    /// 在外部事务内插入凭据（硬校验 `assert_lookup_invariant()`）。
    pub async fn insert_credential_in_tx(
        &self,
        tx: &DatabaseTransaction,
        credential: UserCredential,
    ) -> Result<UserCredential, IdentityError> {
        self.insert_credential_on(tx, credential).await
    }

    /// 在外部事务内更新凭据（硬校验 `assert_lookup_invariant()`）。
    pub async fn update_credential_in_tx(
        &self,
        tx: &DatabaseTransaction,
        credential: UserCredential,
    ) -> Result<UserCredential, IdentityError> {
        self.update_credential_on(tx, credential).await
    }

    /// 在外部事务内按主键查询凭据。
    pub async fn find_credential_by_id_in_tx(
        &self,
        tx: &DatabaseTransaction,
        credential_id: i64,
    ) -> Result<Option<UserCredential>, IdentityError> {
        self.find_credential_by_id_on(tx, credential_id).await
    }

    /// 在外部事务内按 `(credential_type, lookup_hash)` O(1) 反查 `api_key` 或 `passkey`。
    pub async fn find_credential_by_lookup_in_tx(
        &self,
        tx: &DatabaseTransaction,
        credential_type: CredentialType,
        lookup_hash: &str,
    ) -> Result<Option<UserCredential>, IdentityError> {
        self.find_credential_by_lookup_on(tx, credential_type, lookup_hash)
            .await
    }

    /// 在外部事务内列出主体凭据。
    pub async fn list_credentials_by_user_in_tx(
        &self,
        tx: &DatabaseTransaction,
        user_id: i64,
        credential_type: Option<CredentialType>,
        status: Option<CredentialStatus>,
    ) -> Result<Vec<UserCredential>, IdentityError> {
        self.list_credentials_by_user_on(tx, user_id, credential_type, status)
            .await
    }

    /// 在外部事务内强制标记指定 Realm 下所有活跃密码凭据下次登录轮换。
    pub async fn force_rotate_passwords_in_realm_in_tx(
        &self,
        tx: &DatabaseTransaction,
        realm_id: &str,
        actor: &AuditActorStamp,
    ) -> Result<u64, IdentityError> {
        self.force_rotate_passwords_in_realm_on(tx, realm_id, actor)
            .await
    }

    pub(super) async fn insert_credential_on(
        &self,
        conn: &impl ConnectionTrait,
        credential: UserCredential,
    ) -> Result<UserCredential, IdentityError> {
        credential
            .assert_lookup_invariant()
            .map_err(|msg| IdentityError::Configuration(msg.to_owned()))?;
        let backend = conn.get_database_backend();
        let sql = format!(
            "INSERT INTO {} ({CREDENTIALS_COLS}) VALUES ({})",
            self.tables.user_credentials,
            placeholders(24)
        );
        let vals: Vec<Value> = vec![
            credential.id.into(),
            credential.user_id.into(),
            credential.credential_type.as_str().into(),
            credential.label.clone().into(),
            credential.key_prefix.clone().into(),
            credential.secret_hash.clone().into(),
            credential.secret_enc.clone().into(),
            credential.public_data_json.clone().into(),
            credential.status.as_str().into(),
            bool_val(backend, credential.is_must_rotate),
            credential.active_singleton_key.clone().into(),
            credential.lookup_hash.clone().into(),
            opt_ts_val(backend, credential.last_used_at),
            opt_ts_val(backend, credential.expires_at),
            opt_ts_val(backend, credential.revoked_at),
            ts_val(backend, credential.created_at),
            credential.created_by_id.into(),
            credential.created_by_type.clone().into(),
            ts_val(backend, credential.updated_at),
            credential.updated_by_id.into(),
            credential.updated_by_type.clone().into(),
            opt_ts_val(backend, credential.deleted_at),
            credential.deleted_by_id.into(),
            credential.deleted_by_type.clone().into(),
        ];
        conn.execute_raw(statement(backend, &sql, vals))
            .await
            .map_err(|err| map_db_err(err, &self.tables))?;
        Ok(credential)
    }

    pub(super) async fn update_credential_on(
        &self,
        conn: &impl ConnectionTrait,
        credential: UserCredential,
    ) -> Result<UserCredential, IdentityError> {
        credential
            .assert_lookup_invariant()
            .map_err(|msg| IdentityError::Configuration(msg.to_owned()))?;
        let backend = conn.get_database_backend();
        let sql = format!(
            "UPDATE {} SET user_id = ?, credential_type = ?, label = ?, key_prefix = ?, \
             secret_hash = ?, secret_enc = ?, public_data_json = ?, status = ?, \
             is_must_rotate = ?, active_singleton_key = ?, lookup_hash = ?, last_used_at = ?, \
             expires_at = ?, revoked_at = ?, updated_at = ?, updated_by_id = ?, \
             updated_by_type = ?, deleted_at = ?, deleted_by_id = ?, deleted_by_type = ? \
             WHERE id = ?",
            self.tables.user_credentials
        );
        let vals: Vec<Value> = vec![
            credential.user_id.into(),
            credential.credential_type.as_str().into(),
            credential.label.clone().into(),
            credential.key_prefix.clone().into(),
            credential.secret_hash.clone().into(),
            credential.secret_enc.clone().into(),
            credential.public_data_json.clone().into(),
            credential.status.as_str().into(),
            bool_val(backend, credential.is_must_rotate),
            credential.active_singleton_key.clone().into(),
            credential.lookup_hash.clone().into(),
            opt_ts_val(backend, credential.last_used_at),
            opt_ts_val(backend, credential.expires_at),
            opt_ts_val(backend, credential.revoked_at),
            ts_val(backend, credential.updated_at),
            credential.updated_by_id.into(),
            credential.updated_by_type.clone().into(),
            opt_ts_val(backend, credential.deleted_at),
            credential.deleted_by_id.into(),
            credential.deleted_by_type.clone().into(),
            credential.id.into(),
        ];
        let res = conn
            .execute_raw(statement(backend, &sql, vals))
            .await
            .map_err(|err| map_db_err(err, &self.tables))?;
        if res.rows_affected() == 0 {
            return Err(IdentityError::NotFound("credential not found".to_owned()));
        }
        Ok(credential)
    }

    pub(super) async fn find_credential_by_id_on(
        &self,
        conn: &impl ConnectionTrait,
        credential_id: i64,
    ) -> Result<Option<UserCredential>, IdentityError> {
        let backend = conn.get_database_backend();
        let sql = format!(
            "SELECT {CREDENTIALS_COLS} FROM {} WHERE id = ?",
            self.tables.user_credentials
        );
        let row = conn
            .query_one_raw(statement(backend, &sql, vec![credential_id.into()]))
            .await
            .map_err(map_unavailable)?;
        row.as_ref().map(decode_credential).transpose()
    }

    pub(super) async fn find_credential_by_lookup_on(
        &self,
        conn: &impl ConnectionTrait,
        credential_type: CredentialType,
        lookup_hash: &str,
    ) -> Result<Option<UserCredential>, IdentityError> {
        let backend = conn.get_database_backend();
        let sql = format!(
            "SELECT {CREDENTIALS_COLS} FROM {} WHERE credential_type = ? AND lookup_hash = ?",
            self.tables.user_credentials
        );
        let row = conn
            .query_one_raw(statement(
                backend,
                &sql,
                vec![credential_type.as_str().into(), lookup_hash.into()],
            ))
            .await
            .map_err(map_unavailable)?;
        row.as_ref().map(decode_credential).transpose()
    }

    pub(super) async fn list_credentials_by_user_on(
        &self,
        conn: &impl ConnectionTrait,
        user_id: i64,
        credential_type: Option<CredentialType>,
        status: Option<CredentialStatus>,
    ) -> Result<Vec<UserCredential>, IdentityError> {
        let backend = conn.get_database_backend();
        let mut conds = vec!["user_id = ?"];
        let mut vals: Vec<Value> = vec![user_id.into()];
        if let Some(ctype) = credential_type {
            conds.push("credential_type = ?");
            vals.push(ctype.as_str().into());
        }
        if let Some(st) = status {
            conds.push("status = ?");
            vals.push(st.as_str().into());
        }
        let sql = format!(
            "SELECT {CREDENTIALS_COLS} FROM {} WHERE {} ORDER BY id ASC",
            self.tables.user_credentials,
            conds.join(" AND ")
        );
        let rows = conn
            .query_all_raw(statement(backend, &sql, vals))
            .await
            .map_err(map_unavailable)?;
        rows.iter().map(decode_credential).collect()
    }

    pub(super) async fn force_rotate_passwords_in_realm_on(
        &self,
        conn: &impl ConnectionTrait,
        realm_id: &str,
        actor: &AuditActorStamp,
    ) -> Result<u64, IdentityError> {
        let backend = conn.get_database_backend();
        let now = UtcTimestamp::now();
        let sql = format!(
            "UPDATE {} SET is_must_rotate = ?, updated_at = ?, updated_by_id = ?, \
             updated_by_type = ? WHERE credential_type = ? AND status = ? \
             AND user_id IN (SELECT id FROM {} WHERE realm_id = ? AND deleted_at IS NULL)",
            self.tables.user_credentials, self.tables.users
        );
        let res = conn
            .execute_raw(statement(
                backend,
                &sql,
                vec![
                    bool_val(backend, true),
                    ts_val(backend, now),
                    actor.actor_id.into(),
                    actor.actor_type.clone().into(),
                    CredentialType::Password.as_str().into(),
                    CredentialStatus::Active.as_str().into(),
                    realm_id.into(),
                ],
            ))
            .await
            .map_err(map_unavailable)?;
        Ok(res.rows_affected())
    }

    pub(super) async fn list_active_encrypted_credentials_on(
        &self,
        conn: &impl ConnectionTrait,
        after_id: i64,
        limit: u64,
    ) -> Result<Vec<UserCredential>, IdentityError> {
        let backend = conn.get_database_backend();
        let sql = format!(
            "SELECT {CREDENTIALS_COLS} FROM {} \
             WHERE id > ? AND status = ? AND secret_enc IS NOT NULL ORDER BY id ASC LIMIT ?",
            self.tables.user_credentials
        );
        let rows = conn
            .query_all_raw(statement(
                backend,
                &sql,
                vec![
                    after_id.into(),
                    CredentialStatus::Active.as_str().into(),
                    i64::try_from(limit).unwrap_or(i64::MAX).into(),
                ],
            ))
            .await
            .map_err(map_unavailable)?;
        rows.iter().map(decode_credential).collect()
    }
}
