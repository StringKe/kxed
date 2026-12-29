//! `SqlIdentityStore` 主体表（`<p>_users`）分页查询、全 Realm 应急撤权与分批游客清理。

use super::SqlIdentityStore;
use super::codec::{bool_val, decode_user, like_prefix_pattern, row_count, ts_val};
use super::error::map_unavailable;
use super::users::USERS_COLS;
use crate::identity::compat::{AuditActorStamp, UtcTimestamp, generate_security_stamp};
use crate::identity::error::IdentityError;
use crate::identity::model::{CredentialStatus, CredentialType, User, UserKind};
use crate::identity::store::{PageResult, UserSortBy};
use crate::seaorm::sql::{placeholders, statement};
use sea_orm::{ConnectionTrait, DatabaseTransaction, Value};

impl SqlIdentityStore {
    /// 在外部事务内执行全 Realm 应急撤权，吊销会话与 API key。
    pub async fn revoke_realm_all_before_in_tx(
        &self,
        tx: &DatabaseTransaction,
        realm_id: &str,
        before: UtcTimestamp,
        reason: &str,
        actor: &AuditActorStamp,
    ) -> Result<u64, IdentityError> {
        self.revoke_realm_all_before_on(tx, realm_id, before, reason, actor)
            .await
    }

    /// 在外部事务内分批清理指定 Realm 下超过期限的未转正游客及其关联会话、标识与凭据。
    pub async fn purge_expired_guests_in_tx(
        &self,
        tx: &DatabaseTransaction,
        realm_id: &str,
        created_before: UtcTimestamp,
        batch_size: u64,
    ) -> Result<u64, IdentityError> {
        self.purge_expired_guests_on(tx, realm_id, created_before, batch_size)
            .await
    }

    pub(super) async fn list_users_on(
        &self,
        conn: &impl ConnectionTrait,
        realm_id: Option<&str>,
        identifier_prefix: Option<&str>,
        sort: UserSortBy,
        offset: u64,
        limit: u64,
    ) -> Result<PageResult<User>, IdentityError> {
        let backend = conn.get_database_backend();
        let mut conds = Vec::new();
        let mut vals: Vec<Value> = Vec::new();
        if let Some(realm) = realm_id {
            conds.push("u.realm_id = ?".to_owned());
            vals.push(realm.into());
        }
        if let Some(prefix) = identifier_prefix {
            conds.push(format!(
                "EXISTS (SELECT 1 FROM {} i WHERE i.user_id = u.id \
                 AND LOWER(i.identifier_key) LIKE ? ESCAPE '!')",
                self.tables.user_identities
            ));
            vals.push(like_prefix_pattern(prefix).into());
        }
        let where_sql = if conds.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", conds.join(" AND "))
        };
        let count_sql = format!("SELECT COUNT(*) FROM {} u{where_sql}", self.tables.users);
        let total = conn
            .query_one_raw(statement(backend, &count_sql, vals.clone()))
            .await
            .map_err(map_unavailable)?
            .as_ref()
            .map(row_count)
            .transpose()?
            .unwrap_or(0);
        let mut page_vals = vals;
        let order_sql = match sort {
            UserSortBy::IdAsc => "ORDER BY u.id ASC".to_owned(),
            UserSortBy::IdDesc => "ORDER BY u.id DESC".to_owned(),
            UserSortBy::CreatedAtDesc => "ORDER BY u.created_at DESC, u.id DESC".to_owned(),
            UserSortBy::IdentifierAsc => {
                page_vals.push(bool_val(backend, true));
                format!(
                    "ORDER BY COALESCE((SELECT MIN(i.identifier_key) FROM {} i \
                     WHERE i.user_id = u.id AND i.is_primary = ?), '') ASC, u.id ASC",
                    self.tables.user_identities
                )
            }
        };
        let cols_u = USERS_COLS
            .split(',')
            .map(|col| format!("u.{}", col.trim()))
            .collect::<Vec<_>>()
            .join(", ");
        page_vals.push(i64::try_from(limit).unwrap_or(i64::MAX).into());
        page_vals.push(i64::try_from(offset).unwrap_or(i64::MAX).into());
        let page_sql = format!(
            "SELECT {cols_u} FROM {} u{where_sql} {order_sql} LIMIT ? OFFSET ?",
            self.tables.users
        );
        let rows = conn
            .query_all_raw(statement(backend, &page_sql, page_vals))
            .await
            .map_err(map_unavailable)?;
        let items = rows
            .iter()
            .map(decode_user)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(PageResult { items, total })
    }

    pub(super) async fn revoke_realm_all_before_on(
        &self,
        conn: &impl ConnectionTrait,
        realm_id: &str,
        before: UtcTimestamp,
        reason: &str,
        actor: &AuditActorStamp,
    ) -> Result<u64, IdentityError> {
        let backend = conn.get_database_backend();
        let now = UtcTimestamp::now();
        let fresh_stamp = generate_security_stamp().map_err(IdentityError::unavailable)?;
        let user_sql = format!(
            "UPDATE {} SET revoked_before_at = ?, security_stamp = ?, updated_at = ?, \
             updated_by_id = ?, updated_by_type = ?, lock_version = lock_version + 1 \
             WHERE realm_id = ? AND deleted_at IS NULL",
            self.tables.users
        );
        let res = conn
            .execute_raw(statement(
                backend,
                &user_sql,
                vec![
                    ts_val(backend, before),
                    fresh_stamp.into(),
                    ts_val(backend, now),
                    actor.actor_id.into(),
                    actor.actor_type.clone().into(),
                    realm_id.into(),
                ],
            ))
            .await
            .map_err(map_unavailable)?;
        let sess_sql = format!(
            "UPDATE {} SET revoked_at = ?, revoked_reason = ?, active_single_device_key = NULL \
             WHERE realm_id = ? AND revoked_at IS NULL",
            self.tables.user_sessions
        );
        conn.execute_raw(statement(
            backend,
            &sess_sql,
            vec![ts_val(backend, now), reason.into(), realm_id.into()],
        ))
        .await
        .map_err(map_unavailable)?;
        let key_sql = format!(
            "UPDATE {} SET status = ?, revoked_at = ?, lookup_hash = NULL, updated_at = ?, \
             updated_by_id = ?, updated_by_type = ? WHERE credential_type = ? AND status = ? \
             AND user_id IN (SELECT id FROM {} WHERE realm_id = ?)",
            self.tables.user_credentials, self.tables.users
        );
        conn.execute_raw(statement(
            backend,
            &key_sql,
            vec![
                CredentialStatus::Revoked.as_str().into(),
                ts_val(backend, now),
                ts_val(backend, now),
                actor.actor_id.into(),
                actor.actor_type.clone().into(),
                CredentialType::ApiKey.as_str().into(),
                CredentialStatus::Active.as_str().into(),
                realm_id.into(),
            ],
        ))
        .await
        .map_err(map_unavailable)?;
        Ok(res.rows_affected())
    }

    pub(super) async fn purge_expired_guests_on(
        &self,
        conn: &impl ConnectionTrait,
        realm_id: &str,
        created_before: UtcTimestamp,
        batch_size: u64,
    ) -> Result<u64, IdentityError> {
        if batch_size == 0 {
            return Ok(0);
        }
        let backend = conn.get_database_backend();
        let now = UtcTimestamp::now();
        let select_sql = format!(
            "SELECT u.id FROM {} u WHERE u.realm_id = ? AND u.kind = ? AND u.created_at < ? \
             AND NOT EXISTS (SELECT 1 FROM {} s WHERE s.user_id = u.id AND s.revoked_at IS NULL AND s.expires_at > ?) \
             ORDER BY u.id ASC LIMIT ?",
            self.tables.users, self.tables.user_sessions
        );
        let rows = conn
            .query_all_raw(statement(
                backend,
                &select_sql,
                vec![
                    realm_id.into(),
                    UserKind::Guest.as_str().into(),
                    ts_val(backend, created_before),
                    ts_val(backend, now),
                    i64::try_from(batch_size).unwrap_or(i64::MAX).into(),
                ],
            ))
            .await
            .map_err(map_unavailable)?;
        if rows.is_empty() {
            return Ok(0);
        }
        let ids: Vec<Value> = rows
            .iter()
            .map(|r| r.try_get_by_index::<i64>(0).map(Value::from))
            .collect::<Result<_, _>>()
            .map_err(map_unavailable)?;
        let in_clause = placeholders(ids.len());
        for (table, col) in [
            (&self.tables.user_sessions, "user_id"),
            (&self.tables.user_identities, "user_id"),
            (&self.tables.user_credentials, "user_id"),
            (&self.tables.users, "id"),
        ] {
            let del_sql = format!("DELETE FROM {table} WHERE {col} IN ({in_clause})");
            conn.execute_raw(statement(backend, &del_sql, ids.clone()))
                .await
                .map_err(map_unavailable)?;
        }
        Ok(ids.len() as u64)
    }
}
