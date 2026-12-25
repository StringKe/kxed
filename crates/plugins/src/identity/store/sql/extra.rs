//! `SqlIdentityStore` 认证安全流水表（`<p>_user_auth_events`）与账号合并裁决表（`<p>_user_merges`）实现。

use super::SqlIdentityStore;
use super::codec::ts_val;
use super::codec_extra::{decode_auth_event, decode_merge};
use super::error::{map_db_err, map_unavailable};
use crate::identity::error::IdentityError;
use crate::identity::model::{AuthEventRecord, UserMergeRecord};
use crate::seaorm::sql::{placeholders, statement};
use sea_orm::{ConnectionTrait, DatabaseTransaction, Value};

const AUTH_EVENTS_COLS: &str = "id, realm_id, user_id, session_id, event_type, identity_type, \
    identifier_masked, failure_reason, client_ip, user_agent, device_fp, occurred_at, created_at";

const MERGES_COLS: &str = "id, realm_id, from_user_id, to_user_id, evidence_type, reason, \
    merged_at, created_by_id, created_by_type";

impl SqlIdentityStore {
    /// 在外部事务内追加不可变认证安全流水。
    pub async fn append_auth_event_in_tx(
        &self,
        tx: &DatabaseTransaction,
        event: AuthEventRecord,
    ) -> Result<(), IdentityError> {
        self.append_auth_event_on(tx, event).await
    }

    /// 在外部事务内记录受控账号合并裁决。
    pub async fn insert_user_merge_in_tx(
        &self,
        tx: &DatabaseTransaction,
        merge: UserMergeRecord,
    ) -> Result<UserMergeRecord, IdentityError> {
        self.insert_user_merge_on(tx, merge).await
    }

    pub(super) async fn append_auth_event_on(
        &self,
        conn: &impl ConnectionTrait,
        event: AuthEventRecord,
    ) -> Result<(), IdentityError> {
        let backend = conn.get_database_backend();
        let sql = format!(
            "INSERT INTO {} ({AUTH_EVENTS_COLS}) VALUES ({})",
            self.tables.user_auth_events,
            placeholders(13)
        );
        let vals: Vec<Value> = vec![
            event.id.into(),
            event.realm_id.into(),
            event.user_id.into(),
            event.session_id.into(),
            event.event_type.into(),
            event.identity_type.into(),
            event.identifier_masked.into(),
            event.failure_reason.into(),
            event.client_ip.into(),
            event.user_agent.into(),
            event.device_fp.into(),
            ts_val(backend, event.occurred_at),
            ts_val(backend, event.created_at),
        ];
        conn.execute_raw(statement(backend, &sql, vals))
            .await
            .map_err(|err| map_db_err(err, &self.tables))?;
        Ok(())
    }

    pub(super) async fn list_auth_events_by_user_on(
        &self,
        conn: &impl ConnectionTrait,
        user_id: i64,
        limit: u64,
    ) -> Result<Vec<AuthEventRecord>, IdentityError> {
        let backend = conn.get_database_backend();
        let sql = format!(
            "SELECT {AUTH_EVENTS_COLS} FROM {} WHERE user_id = ? \
             ORDER BY occurred_at DESC, id DESC LIMIT ?",
            self.tables.user_auth_events
        );
        let rows = conn
            .query_all_raw(statement(
                backend,
                &sql,
                vec![
                    user_id.into(),
                    i64::try_from(limit).unwrap_or(i64::MAX).into(),
                ],
            ))
            .await
            .map_err(map_unavailable)?;
        rows.iter().map(decode_auth_event).collect()
    }

    pub(super) async fn insert_user_merge_on(
        &self,
        conn: &impl ConnectionTrait,
        merge: UserMergeRecord,
    ) -> Result<UserMergeRecord, IdentityError> {
        let backend = conn.get_database_backend();
        let sql = format!(
            "INSERT INTO {} ({MERGES_COLS}) VALUES ({})",
            self.tables.user_merges,
            placeholders(9)
        );
        let vals: Vec<Value> = vec![
            merge.id.into(),
            merge.realm_id.clone().into(),
            merge.from_user_id.into(),
            merge.to_user_id.into(),
            merge.evidence_type.clone().into(),
            merge.reason.clone().into(),
            ts_val(backend, merge.merged_at),
            merge.created_by_id.into(),
            merge.created_by_type.clone().into(),
        ];
        conn.execute_raw(statement(backend, &sql, vals))
            .await
            .map_err(|err| map_db_err(err, &self.tables))?;
        Ok(merge)
    }

    pub(super) async fn find_merge_by_from_user_on(
        &self,
        conn: &impl ConnectionTrait,
        from_user_id: i64,
    ) -> Result<Option<UserMergeRecord>, IdentityError> {
        let backend = conn.get_database_backend();
        let sql = format!(
            "SELECT {MERGES_COLS} FROM {} WHERE from_user_id = ?",
            self.tables.user_merges
        );
        let row = conn
            .query_one_raw(statement(backend, &sql, vec![from_user_id.into()]))
            .await
            .map_err(map_unavailable)?;
        row.as_ref().map(decode_merge).transpose()
    }
}
