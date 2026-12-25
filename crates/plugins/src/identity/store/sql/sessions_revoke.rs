//! `SqlIdentityStore` 会话吊销、切租户与分批清理实现。

use super::SqlIdentityStore;
use super::codec::ts_val;
use super::error::map_unavailable;
use crate::identity::compat::UtcTimestamp;
use crate::identity::error::IdentityError;
use crate::identity::model::SessionKind;
use crate::seaorm::sql::{placeholders, statement};
use sea_orm::{ConnectionTrait, DatabaseTransaction, Value};

impl SqlIdentityStore {
    /// 在外部事务内吊销单条会话并释放单设备占位锁。
    pub async fn revoke_session_in_tx(
        &self,
        tx: &DatabaseTransaction,
        session_id: i64,
        reason: &str,
        now: UtcTimestamp,
    ) -> Result<bool, IdentityError> {
        self.revoke_session_on(tx, session_id, reason, now).await
    }

    /// 在外部事务内批量吊销主体的活跃会话。
    pub async fn revoke_user_sessions_in_tx(
        &self,
        tx: &DatabaseTransaction,
        user_id: i64,
        session_kind: Option<SessionKind>,
        except_session_id: Option<i64>,
        reason: &str,
        now: UtcTimestamp,
    ) -> Result<u64, IdentityError> {
        self.revoke_user_sessions_on(tx, user_id, session_kind, except_session_id, reason, now)
            .await
    }

    /// 在外部事务内批量吊销指定租户下的活跃会话。
    pub async fn revoke_tenant_sessions_in_tx(
        &self,
        tx: &DatabaseTransaction,
        tenant_id: &str,
        reason: &str,
        now: UtcTimestamp,
    ) -> Result<u64, IdentityError> {
        self.revoke_tenant_sessions_on(tx, tenant_id, reason, now)
            .await
    }

    /// 在外部事务内切换会话所属租户（不改动 `absolute_expires_at` 硬上限）。
    pub async fn switch_session_tenant_in_tx(
        &self,
        tx: &DatabaseTransaction,
        session_id: i64,
        new_tenant_id: &str,
    ) -> Result<bool, IdentityError> {
        self.switch_session_tenant_on(tx, session_id, new_tenant_id)
            .await
    }

    /// 在外部事务内按 `LIMIT` 分批清理过期与超过保留期的已吊销会话。
    pub async fn purge_expired_sessions_in_tx(
        &self,
        tx: &DatabaseTransaction,
        expired_before: UtcTimestamp,
        revoked_before: UtcTimestamp,
        batch_size: u64,
    ) -> Result<u64, IdentityError> {
        self.purge_expired_sessions_on(tx, expired_before, revoked_before, batch_size)
            .await
    }

    pub(super) async fn revoke_session_on(
        &self,
        conn: &impl ConnectionTrait,
        session_id: i64,
        reason: &str,
        now: UtcTimestamp,
    ) -> Result<bool, IdentityError> {
        let backend = conn.get_database_backend();
        let sql = format!(
            "UPDATE {} SET revoked_at = ?, revoked_reason = ?, active_single_device_key = NULL \
             WHERE id = ? AND revoked_at IS NULL",
            self.tables.user_sessions
        );
        let res = conn
            .execute_raw(statement(
                backend,
                &sql,
                vec![ts_val(backend, now), reason.into(), session_id.into()],
            ))
            .await
            .map_err(map_unavailable)?;
        Ok(res.rows_affected() > 0)
    }

    pub(super) async fn revoke_user_sessions_on(
        &self,
        conn: &impl ConnectionTrait,
        user_id: i64,
        session_kind: Option<SessionKind>,
        except_session_id: Option<i64>,
        reason: &str,
        now: UtcTimestamp,
    ) -> Result<u64, IdentityError> {
        let backend = conn.get_database_backend();
        let mut vals: Vec<Value> = vec![ts_val(backend, now), reason.into(), user_id.into()];
        let mut extra = String::new();
        if let Some(kind) = session_kind {
            extra.push_str(" AND session_kind = ?");
            vals.push(kind.as_str().into());
        }
        if let Some(except_id) = except_session_id {
            extra.push_str(" AND id <> ?");
            vals.push(except_id.into());
        }
        let sql = format!(
            "UPDATE {} SET revoked_at = ?, revoked_reason = ?, active_single_device_key = NULL \
             WHERE user_id = ? AND revoked_at IS NULL{extra}",
            self.tables.user_sessions
        );
        let res = conn
            .execute_raw(statement(backend, &sql, vals))
            .await
            .map_err(map_unavailable)?;
        Ok(res.rows_affected())
    }

    pub(super) async fn revoke_tenant_sessions_on(
        &self,
        conn: &impl ConnectionTrait,
        tenant_id: &str,
        reason: &str,
        now: UtcTimestamp,
    ) -> Result<u64, IdentityError> {
        let backend = conn.get_database_backend();
        let sql = format!(
            "UPDATE {} SET revoked_at = ?, revoked_reason = ?, active_single_device_key = NULL \
             WHERE tenant_id = ? AND revoked_at IS NULL",
            self.tables.user_sessions
        );
        let res = conn
            .execute_raw(statement(
                backend,
                &sql,
                vec![ts_val(backend, now), reason.into(), tenant_id.into()],
            ))
            .await
            .map_err(map_unavailable)?;
        Ok(res.rows_affected())
    }

    pub(super) async fn switch_session_tenant_on(
        &self,
        conn: &impl ConnectionTrait,
        session_id: i64,
        new_tenant_id: &str,
    ) -> Result<bool, IdentityError> {
        let backend = conn.get_database_backend();
        let sql = format!(
            "UPDATE {} SET tenant_id = ? WHERE id = ? AND revoked_at IS NULL",
            self.tables.user_sessions
        );
        let res = conn
            .execute_raw(statement(
                backend,
                &sql,
                vec![new_tenant_id.into(), session_id.into()],
            ))
            .await
            .map_err(map_unavailable)?;
        Ok(res.rows_affected() > 0)
    }

    pub(super) async fn purge_expired_sessions_on(
        &self,
        conn: &impl ConnectionTrait,
        expired_before: UtcTimestamp,
        revoked_before: UtcTimestamp,
        batch_size: u64,
    ) -> Result<u64, IdentityError> {
        if batch_size == 0 {
            return Ok(0);
        }
        let backend = conn.get_database_backend();
        let select_sql = format!(
            "SELECT id FROM {} \
             WHERE expires_at < ? OR absolute_expires_at < ? \
             OR (revoked_at IS NOT NULL AND revoked_at < ?) \
             ORDER BY id ASC LIMIT ?",
            self.tables.user_sessions
        );
        let rows = conn
            .query_all_raw(statement(
                backend,
                &select_sql,
                vec![
                    ts_val(backend, expired_before),
                    ts_val(backend, expired_before),
                    ts_val(backend, revoked_before),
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
        let del_sql = format!(
            "DELETE FROM {} WHERE id IN ({})",
            self.tables.user_sessions,
            placeholders(ids.len())
        );
        let res = conn
            .execute_raw(statement(backend, &del_sql, ids))
            .await
            .map_err(map_unavailable)?;
        Ok(res.rows_affected())
    }
}
