//! `SqlIdentityStore` 在线会话表（`<p>_user_sessions`）：签发、单次 `JOIN` 热路径查询与原子续期。

use super::SqlIdentityStore;
use super::codec::{decode_err, decode_user_prefixed, opt_ts_val, ts_val};
use super::codec_extra::{decode_session, decode_session_prefixed};
use super::error::{map_db_err, map_unavailable};
use super::users::USERS_COLS;
use crate::identity::compat::UtcTimestamp;
use crate::identity::error::IdentityError;
use crate::identity::model::{SessionWithUser, UserSession};
use crate::seaorm::sql::{placeholders, statement};
use sea_orm::{ConnectionTrait, DatabaseTransaction, Value};

pub(super) const SESSIONS_COLS: &str = "id, user_id, realm_id, session_kind, token_hash, \
    device_id, device_name, impersonator_user_id, tenant_id, amr_json, \
    active_single_device_key, last_seen_ip, last_seen_at, expires_at, absolute_expires_at, \
    revoked_at, revoked_reason, created_at";

impl SqlIdentityStore {
    /// 在外部事务内签发并落库在线会话。
    pub async fn insert_session_in_tx(
        &self,
        tx: &DatabaseTransaction,
        session: UserSession,
    ) -> Result<UserSession, IdentityError> {
        self.insert_session_on(tx, session).await
    }

    /// 在外部事务内原子条件续期与更新活跃时间（不突破 `absolute_expires_at`）。
    pub async fn touch_and_renew_session_in_tx(
        &self,
        tx: &DatabaseTransaction,
        session_id: i64,
        new_expires_at: UtcTimestamp,
        last_seen_at: UtcTimestamp,
        last_seen_ip: Option<&str>,
    ) -> Result<bool, IdentityError> {
        self.touch_and_renew_session_on(tx, session_id, new_expires_at, last_seen_at, last_seen_ip)
            .await
    }

    pub(super) async fn insert_session_on(
        &self,
        conn: &impl ConnectionTrait,
        session: UserSession,
    ) -> Result<UserSession, IdentityError> {
        let backend = conn.get_database_backend();
        let amr_json = serde_json::to_string(&session.amr)
            .map_err(|err| IdentityError::invalid_input("amr", err.to_string()))?;
        let sql = format!(
            "INSERT INTO {} ({SESSIONS_COLS}) VALUES ({})",
            self.tables.user_sessions,
            placeholders(18)
        );
        let vals: Vec<Value> = vec![
            session.id.into(),
            session.user_id.into(),
            session.realm_id.clone().into(),
            session.session_kind.as_str().into(),
            session.token_hash.clone().into(),
            session.device_id.clone().into(),
            session.device_name.clone().into(),
            session.impersonator_user_id.into(),
            session.tenant_id.clone().into(),
            amr_json.into(),
            session.active_single_device_key.clone().into(),
            session.last_seen_ip.clone().into(),
            ts_val(backend, session.last_seen_at),
            ts_val(backend, session.expires_at),
            ts_val(backend, session.absolute_expires_at),
            opt_ts_val(backend, session.revoked_at),
            session.revoked_reason.clone().into(),
            ts_val(backend, session.created_at),
        ];
        conn.execute_raw(statement(backend, &sql, vals))
            .await
            .map_err(|err| map_db_err(err, &self.tables))?;
        Ok(session)
    }

    pub(super) async fn find_session_with_user_by_token_hash_on(
        &self,
        conn: &impl ConnectionTrait,
        token_hash: &str,
    ) -> Result<Option<SessionWithUser>, IdentityError> {
        let backend = conn.get_database_backend();
        let projection = format!(
            "{}, {}, {}",
            aliased_cols(SESSIONS_COLS, "s", "s_"),
            aliased_cols(USERS_COLS, "u", "u_"),
            aliased_cols(USERS_COLS, "imp", "imp_"),
        );
        let sql = format!(
            "SELECT {projection} FROM {} s \
             INNER JOIN {} u ON u.id = s.user_id \
             LEFT JOIN {} imp ON imp.id = s.impersonator_user_id \
             WHERE s.token_hash = ?",
            self.tables.user_sessions, self.tables.users, self.tables.users
        );
        let Some(row) = conn
            .query_one_raw(statement(backend, &sql, vec![token_hash.into()]))
            .await
            .map_err(map_unavailable)?
        else {
            return Ok(None);
        };
        let session = decode_session_prefixed(&row, "s_")?;
        let user = decode_user_prefixed(&row, "u_")?;
        let imp_id: Option<i64> = row.try_get("", "imp_id").map_err(decode_err)?;
        let impersonator = if imp_id.is_some() {
            Some(decode_user_prefixed(&row, "imp_")?)
        } else {
            None
        };
        Ok(Some(SessionWithUser {
            session,
            user,
            impersonator,
        }))
    }

    pub(super) async fn find_session_by_id_on(
        &self,
        conn: &impl ConnectionTrait,
        session_id: i64,
    ) -> Result<Option<UserSession>, IdentityError> {
        let backend = conn.get_database_backend();
        let sql = format!(
            "SELECT {SESSIONS_COLS} FROM {} WHERE id = ?",
            self.tables.user_sessions
        );
        let row = conn
            .query_one_raw(statement(backend, &sql, vec![session_id.into()]))
            .await
            .map_err(map_unavailable)?;
        row.as_ref().map(decode_session).transpose()
    }

    pub(super) async fn list_active_sessions_by_user_on(
        &self,
        conn: &impl ConnectionTrait,
        user_id: i64,
        now: UtcTimestamp,
    ) -> Result<Vec<UserSession>, IdentityError> {
        let backend = conn.get_database_backend();
        let sql = format!(
            "SELECT {SESSIONS_COLS} FROM {} \
             WHERE user_id = ? AND revoked_at IS NULL \
             AND expires_at > ? AND absolute_expires_at > ? \
             ORDER BY created_at ASC, id ASC",
            self.tables.user_sessions
        );
        let rows = conn
            .query_all_raw(statement(
                backend,
                &sql,
                vec![user_id.into(), ts_val(backend, now), ts_val(backend, now)],
            ))
            .await
            .map_err(map_unavailable)?;
        rows.iter().map(decode_session).collect()
    }

    pub(super) async fn touch_and_renew_session_on(
        &self,
        conn: &impl ConnectionTrait,
        session_id: i64,
        new_expires_at: UtcTimestamp,
        last_seen_at: UtcTimestamp,
        last_seen_ip: Option<&str>,
    ) -> Result<bool, IdentityError> {
        let backend = conn.get_database_backend();
        let mut vals = vec![
            ts_val(backend, new_expires_at),
            ts_val(backend, new_expires_at),
            ts_val(backend, last_seen_at),
        ];
        let ip_set = if let Some(ip) = last_seen_ip {
            vals.push(ip.into());
            ", last_seen_ip = ?"
        } else {
            ""
        };
        vals.push(session_id.into());
        let sql = format!(
            "UPDATE {} SET expires_at = CASE WHEN ? < absolute_expires_at THEN ? \
             ELSE absolute_expires_at END, last_seen_at = ?{ip_set} \
             WHERE id = ? AND revoked_at IS NULL",
            self.tables.user_sessions
        );
        let res = conn
            .execute_raw(statement(backend, &sql, vals))
            .await
            .map_err(map_unavailable)?;
        Ok(res.rows_affected() > 0)
    }
}

fn aliased_cols(cols: &str, table_alias: &str, col_prefix: &str) -> String {
    cols.split(',')
        .map(|col| {
            let name = col.trim();
            format!("{table_alias}.{name} AS {col_prefix}{name}")
        })
        .collect::<Vec<_>>()
        .join(", ")
}
