use crate::domain_events::error::DomainEventError;
use crate::domain_events::store::schema::{create_statements, probes, DOMAIN_OUTBOX_TABLE};
use crate::domain_events::store::sql_inbox::{commit_inbox_sql, get_watermark_sql, has_inbox_sql};
use crate::domain_events::store::sql_query::{
    col_i64, decode_outbox_row, list_dead_letters_sql, list_sent_for_replay_sql,
    retry_all_dead_letters_sql, retry_dead_letter_sql, OUTBOX_SELECT_COLS,
};
use crate::domain_events::store::{DomainEventStore, InboxCommit};
use crate::domain_events::types::{NewOutboxRecord, OutboxRecord, WatermarkRecord};
use crate::seaorm::sql::{bounded_text, execute_statements, placeholders, statement};
use crate::seaorm::{dialect, schema_current};
use futures_util::future::BoxFuture;
use sea_orm::{ConnectionTrait, DatabaseConnection, DbErr, Value};

const MAX_ERROR_BYTES: usize = 512;

/// 基于 SeaORM 的跨方言（SQLite / PG / MySQL / TiDB）领域事件存储。
#[derive(Clone, Debug)]
pub struct SqlDomainEventStore {
    db: DatabaseConnection,
}

impl SqlDomainEventStore {
    pub fn new(db: DatabaseConnection) -> Self {
        Self { db }
    }

    pub fn connection(&self) -> &DatabaseConnection {
        &self.db
    }

    /// 幂等建表与索引，适用于测试或独立初始化场景。
    pub async fn migrate(db: &DatabaseConnection) -> Result<(), DbErr> {
        let sql_dialect = dialect(db).await?;
        let probe_list = probes();
        let probe_refs: Vec<&str> = probe_list.iter().map(String::as_str).collect();
        if schema_current(db, &probe_refs, &[] as &[&str]).await? {
            return Ok(());
        }
        execute_statements(db, &create_statements(sql_dialect)).await
    }

    /// 探测三张托管表与列是否就绪。
    pub async fn check_tables(&self) -> Result<(), DomainEventError> {
        for sql in probes() {
            self.db
                .query_one_raw(statement(self.db.get_database_backend(), &sql, vec![]))
                .await
                .map_err(|err| DomainEventError::store("check_tables", err))?;
        }
        Ok(())
    }
}

/// 在调用方的数据库连接或事务内写入 Outbox 记录，保证与业务写库同事务原子提交或回滚。
pub async fn insert_outbox_in_tx<C: ConnectionTrait>(
    db: &C,
    record: &NewOutboxRecord,
) -> Result<OutboxRecord, DomainEventError> {
    let backend = db.get_database_backend();
    let sql = format!(
        "INSERT INTO {DOMAIN_OUTBOX_TABLE} (\
            event_id, source_service, event_name, schema_version, idempotency_key, \
            partition_key, entity_key, payload_json, occurred_at_ms, source_updated_at_ms, \
            status, attempts, max_attempts, next_attempt_at_ms, lease_owner, lease_until_ms, \
            last_error, created_at_ms, sent_at_ms\
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'pending', 0, ?, ?, NULL, 0, NULL, ?, NULL)"
    );
    let values = vec![
        Value::from(record.event_id.clone()),
        Value::from(record.source_service.clone()),
        Value::from(record.event_name.clone()),
        Value::from(i32::try_from(record.schema_version).unwrap_or(i32::MAX)),
        Value::from(record.idempotency_key.clone()),
        Value::from(record.partition_key.clone()),
        Value::from(record.entity_key.clone()),
        Value::from(record.payload_json.clone()),
        Value::from(record.occurred_at_ms),
        Value::from(record.source_updated_at_ms),
        Value::from(i32::try_from(record.max_attempts).unwrap_or(i32::MAX)),
        Value::from(record.created_at_ms),
        Value::from(record.created_at_ms),
    ];
    db.execute_raw(statement(backend, &sql, values))
        .await
        .map_err(|err| DomainEventError::store("insert_outbox", err))?;

    let select_sql =
        format!("SELECT {OUTBOX_SELECT_COLS} FROM {DOMAIN_OUTBOX_TABLE} WHERE event_id = ?");
    let row = db
        .query_one_raw(statement(
            backend,
            &select_sql,
            vec![Value::from(record.event_id.clone())],
        ))
        .await
        .map_err(|err| DomainEventError::store("select_inserted_outbox", err))?
        .ok_or_else(|| DomainEventError::store("select_inserted_outbox", "inserted row missing"))?;
    decode_outbox_row(&row)
}

impl DomainEventStore for SqlDomainEventStore {
    fn insert_outbox(
        &self,
        record: NewOutboxRecord,
    ) -> BoxFuture<'_, Result<OutboxRecord, DomainEventError>> {
        Box::pin(async move { insert_outbox_in_tx(&self.db, &record).await })
    }

    fn claim_outbox(
        &self,
        owner: &str,
        now_ms: i64,
        lease_until_ms: i64,
        limit: u32,
    ) -> BoxFuture<'_, Result<Vec<OutboxRecord>, DomainEventError>> {
        let owner = owner.to_owned();
        Box::pin(async move {
            let backend = self.db.get_database_backend();
            let cand_sql = format!(
                "SELECT id FROM {DOMAIN_OUTBOX_TABLE} \
                 WHERE status = 'pending' AND next_attempt_at_ms <= ? AND lease_until_ms <= ? \
                 ORDER BY id LIMIT ?"
            );
            let rows = self
                .db
                .query_all_raw(statement(
                    backend,
                    &cand_sql,
                    vec![
                        Value::from(now_ms),
                        Value::from(now_ms),
                        Value::from(i64::from(limit)),
                    ],
                ))
                .await
                .map_err(|err| DomainEventError::store("claim_candidates", err))?;
            let ids = rows
                .iter()
                .map(|row| col_i64(row, 0))
                .collect::<Result<Vec<_>, _>>()?;
            if ids.is_empty() {
                return Ok(Vec::new());
            }
            let upd_sql = format!(
                "UPDATE {DOMAIN_OUTBOX_TABLE} \
                 SET lease_owner = ?, lease_until_ms = ?, attempts = attempts + 1 \
                 WHERE status = 'pending' AND next_attempt_at_ms <= ? AND lease_until_ms <= ? \
                 AND id IN ({})",
                placeholders(ids.len())
            );
            let mut vals = vec![
                Value::from(owner.clone()),
                Value::from(lease_until_ms),
                Value::from(now_ms),
                Value::from(now_ms),
            ];
            vals.extend(ids.into_iter().map(Value::from));
            self.db
                .execute_raw(statement(backend, &upd_sql, vals))
                .await
                .map_err(|err| DomainEventError::store("claim_update", err))?;

            let read_sql = format!(
                "SELECT {OUTBOX_SELECT_COLS} FROM {DOMAIN_OUTBOX_TABLE} \
                 WHERE status = 'pending' AND lease_owner = ? ORDER BY id"
            );
            let claimed = self
                .db
                .query_all_raw(statement(backend, &read_sql, vec![Value::from(owner)]))
                .await
                .map_err(|err| DomainEventError::store("claim_read", err))?;
            claimed.iter().map(decode_outbox_row).collect()
        })
    }

    fn mark_sent(
        &self,
        owner: &str,
        id: i64,
        sent_at_ms: i64,
    ) -> BoxFuture<'_, Result<bool, DomainEventError>> {
        let sql = format!(
            "UPDATE {DOMAIN_OUTBOX_TABLE} \
             SET status = 'sent', lease_owner = NULL, lease_until_ms = 0, \
             last_error = NULL, sent_at_ms = ? WHERE id = ? AND lease_owner = ?"
        );
        let vals = vec![
            Value::from(sent_at_ms),
            Value::from(id),
            Value::from(owner.to_owned()),
        ];
        Box::pin(exec_affected(&self.db, "mark_sent", sql, vals))
    }

    fn reschedule(
        &self,
        owner: &str,
        id: i64,
        next_attempt_at_ms: i64,
        error: &str,
    ) -> BoxFuture<'_, Result<bool, DomainEventError>> {
        let sql = format!(
            "UPDATE {DOMAIN_OUTBOX_TABLE} \
             SET lease_owner = NULL, lease_until_ms = 0, next_attempt_at_ms = ?, \
             last_error = ? WHERE id = ? AND lease_owner = ?"
        );
        let vals = vec![
            Value::from(next_attempt_at_ms),
            Value::from(bounded_text(error, MAX_ERROR_BYTES)),
            Value::from(id),
            Value::from(owner.to_owned()),
        ];
        Box::pin(exec_affected(&self.db, "reschedule", sql, vals))
    }

    fn mark_dead_letter(
        &self,
        owner: &str,
        id: i64,
        error: &str,
    ) -> BoxFuture<'_, Result<bool, DomainEventError>> {
        let sql = format!(
            "UPDATE {DOMAIN_OUTBOX_TABLE} \
             SET status = 'dead_letter', lease_owner = NULL, lease_until_ms = 0, \
             last_error = ? WHERE id = ? AND lease_owner = ?"
        );
        let vals = vec![
            Value::from(bounded_text(error, MAX_ERROR_BYTES)),
            Value::from(id),
            Value::from(owner.to_owned()),
        ];
        Box::pin(exec_affected(&self.db, "mark_dead_letter", sql, vals))
    }

    fn surrender_leases(
        &self,
        owner: &str,
        _now_ms: i64,
    ) -> BoxFuture<'_, Result<u64, DomainEventError>> {
        let owner = owner.to_owned();
        Box::pin(async move {
            let sql = format!(
                "UPDATE {DOMAIN_OUTBOX_TABLE} \
                 SET lease_owner = NULL, lease_until_ms = 0, \
                 attempts = CASE WHEN attempts > 0 THEN attempts - 1 ELSE 0 END \
                 WHERE status = 'pending' AND lease_owner = ?"
            );
            let res = self
                .db
                .execute_raw(statement(
                    self.db.get_database_backend(),
                    &sql,
                    vec![Value::from(owner)],
                ))
                .await
                .map_err(|err| DomainEventError::store("surrender_leases", err))?;
            Ok(res.rows_affected())
        })
    }

    fn list_dead_letters(
        &self,
        limit: u32,
    ) -> BoxFuture<'_, Result<Vec<OutboxRecord>, DomainEventError>> {
        Box::pin(async move { list_dead_letters_sql(&self.db, limit).await })
    }

    fn retry_dead_letter(
        &self,
        event_id: &str,
        now_ms: i64,
    ) -> BoxFuture<'_, Result<bool, DomainEventError>> {
        let event_id = event_id.to_owned();
        Box::pin(async move { retry_dead_letter_sql(&self.db, &event_id, now_ms).await })
    }

    fn retry_all_dead_letters(&self, now_ms: i64) -> BoxFuture<'_, Result<u64, DomainEventError>> {
        Box::pin(async move { retry_all_dead_letters_sql(&self.db, now_ms).await })
    }

    fn list_sent_for_replay(
        &self,
        event_name: &str,
        from_occurred_at_ms: Option<i64>,
        to_occurred_at_ms: Option<i64>,
        limit: u32,
    ) -> BoxFuture<'_, Result<Vec<OutboxRecord>, DomainEventError>> {
        let event_name = event_name.to_owned();
        Box::pin(async move {
            list_sent_for_replay_sql(
                &self.db,
                &event_name,
                from_occurred_at_ms,
                to_occurred_at_ms,
                limit,
            )
            .await
        })
    }

    fn has_inbox_event(
        &self,
        consumer_group: &str,
        source_service: &str,
        event_id: &str,
    ) -> BoxFuture<'_, Result<bool, DomainEventError>> {
        let (cg, src, eid) = (
            consumer_group.to_owned(),
            source_service.to_owned(),
            event_id.to_owned(),
        );
        Box::pin(async move { has_inbox_sql(&self.db, &cg, &src, &eid).await })
    }

    fn get_watermark(
        &self,
        consumer_group: &str,
        entity_key: &str,
    ) -> BoxFuture<'_, Result<Option<WatermarkRecord>, DomainEventError>> {
        let (cg, ek) = (consumer_group.to_owned(), entity_key.to_owned());
        Box::pin(async move { get_watermark_sql(&self.db, &cg, &ek).await })
    }

    fn commit_inbox(&self, commit: InboxCommit) -> BoxFuture<'_, Result<bool, DomainEventError>> {
        Box::pin(async move { commit_inbox_sql(&self.db, commit).await })
    }
}

async fn exec_affected(
    db: &DatabaseConnection,
    op: &'static str,
    sql: String,
    values: Vec<Value>,
) -> Result<bool, DomainEventError> {
    let res = db
        .execute_raw(statement(db.get_database_backend(), &sql, values))
        .await
        .map_err(|err| DomainEventError::store(op, err))?;
    Ok(res.rows_affected() > 0)
}
