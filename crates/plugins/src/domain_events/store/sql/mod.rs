mod trait_impl;

use crate::domain_events::error::DomainEventError;
use crate::domain_events::store::schema::{create_statements, probes, DOMAIN_OUTBOX_TABLE};
use crate::domain_events::store::sql_inbox::execute_inbox_tx_sql;
use crate::domain_events::store::sql_query::{decode_outbox_row, OUTBOX_SELECT_COLS};
use crate::domain_events::tables::DomainEventTables;
use crate::domain_events::types::{
    DomainEventEnvelope, InboxOutcome, NewOutboxRecord, OutboxRecord, VersionedKey,
};
use crate::seaorm::sql::{execute_statements, placeholders, statement};
use crate::seaorm::{dialect, schema_current};
use futures_util::future::BoxFuture;
use kxed_core::database::{validate_table_name, TableNameError};
use kxed_core::AppErr;
use sea_orm::{
    ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbErr, QueryResult, Value,
};

/// 基于 SeaORM 的跨方言（SQLite / PG / MySQL / TiDB）领域事件存储。
#[derive(Clone, Debug)]
pub struct SqlDomainEventStore {
    db: DatabaseConnection,
    tables: DomainEventTables,
}

impl SqlDomainEventStore {
    pub fn new(db: DatabaseConnection) -> Self {
        Self {
            db,
            tables: DomainEventTables::default(),
        }
    }

    /// 绑定自定义物理表名（逐表覆写并校验合法性与互异性）。
    pub fn with_tables(mut self, tables: DomainEventTables) -> Result<Self, TableNameError> {
        tables.validate()?;
        self.tables = tables;
        Ok(self)
    }

    /// 按统一前缀生成领域事件物理表名（`<prefix>_domain_outbox` / `<prefix>_domain_inbox` / `<prefix>_domain_watermark`）。
    pub fn with_table_prefix(self, prefix: impl AsRef<str>) -> Result<Self, TableNameError> {
        self.with_tables(DomainEventTables::with_prefix(prefix.as_ref())?)
    }

    /// 返回当前生效的物理表名配置。
    pub fn tables(&self) -> &DomainEventTables {
        &self.tables
    }

    pub fn connection(&self) -> &DatabaseConnection {
        &self.db
    }

    /// 使用默认表名幂等建表与索引，适用于测试或独立初始化场景。
    pub async fn migrate(db: &DatabaseConnection) -> Result<(), DbErr> {
        Self::migrate_with_tables(db, &DomainEventTables::default()).await
    }

    /// 使用自定义表名配置幂等建表与索引。
    pub async fn migrate_with_tables(
        db: &DatabaseConnection,
        tables: &DomainEventTables,
    ) -> Result<(), DbErr> {
        tables
            .validate()
            .map_err(|err| DbErr::Custom(err.to_string()))?;
        let sql_dialect = dialect(db).await?;
        let probe_list = probes(tables);
        let probe_refs: Vec<&str> = probe_list.iter().map(String::as_str).collect();
        if schema_current(db, &probe_refs, &[] as &[&str]).await? {
            return crate::domain_events::store::history_migration::ensure_history_indexes(
                db,
                sql_dialect,
                tables,
            )
            .await;
        }
        execute_statements(db, &create_statements(sql_dialect, tables)).await
    }

    /// 使用当前 store 绑定的表名配置幂等建表与索引。
    pub async fn migrate_tables(&self) -> Result<(), DbErr> {
        Self::migrate_with_tables(&self.db, &self.tables).await
    }

    /// 探测三张托管表与列是否就绪。
    pub async fn check_tables(&self) -> Result<(), DomainEventError> {
        for sql in probes(&self.tables) {
            self.db
                .query_one_raw(statement(self.db.get_database_backend(), &sql, vec![]))
                .await
                .map_err(|err| DomainEventError::store("check_tables", err))?;
        }
        Ok(())
    }

    /// 在调用方的数据库连接或事务内写入当前 store 对应的 Outbox 表。
    pub async fn insert_outbox_in_tx_on<C: ConnectionTrait>(
        &self,
        db: &C,
        record: &NewOutboxRecord,
    ) -> Result<OutboxRecord, DomainEventError> {
        insert_outbox_in_tx_with_table(db, &self.tables.outbox, record).await
    }

    /// 在单个数据库事务内原子执行 Inbox 去重抢占、权威版本水位校验与业务 SQL 写入；失败则整事务回滚以便重试。
    pub async fn execute_inbox_tx<F>(
        &self,
        consumer_group: &str,
        envelope: &DomainEventEnvelope,
        versioned_key: Option<VersionedKey>,
        business_write: F,
    ) -> Result<InboxOutcome, DomainEventError>
    where
        F: for<'tx> FnOnce(&'tx DatabaseTransaction) -> BoxFuture<'tx, Result<(), AppErr>>
            + Send
            + 'static,
    {
        let group = consumer_group.to_owned();
        execute_inbox_tx_sql(
            &self.db,
            &self.tables.inbox,
            &self.tables.watermark,
            consumer_group,
            envelope,
            versioned_key,
            Box::new(move |tx| {
                Box::pin(async move {
                    business_write(tx)
                        .await
                        .map_err(|err| DomainEventError::Handler {
                            consumer_group: group,
                            message: err.to_string(),
                        })
                })
            }),
        )
        .await
    }
}

/// 在调用方的数据库连接或事务内写入默认 Outbox 表（`kxed_domain_outbox`），保证与业务写库同事务原子提交或回滚。
pub async fn insert_outbox_in_tx<C: ConnectionTrait>(
    db: &C,
    record: &NewOutboxRecord,
) -> Result<OutboxRecord, DomainEventError> {
    insert_outbox_in_tx_with_table(db, DOMAIN_OUTBOX_TABLE, record).await
}

/// 在调用方的数据库连接或事务内写入指定 Outbox 表，保证与业务写库同事务原子提交或回滚。
pub async fn insert_outbox_in_tx_with_table<C: ConnectionTrait>(
    db: &C,
    outbox_table: &str,
    record: &NewOutboxRecord,
) -> Result<OutboxRecord, DomainEventError> {
    validate_table_name(outbox_table)
        .map_err(|err| DomainEventError::InvalidArgument(err.to_string()))?;
    let backend = db.get_database_backend();
    let id = kxed_utils::id::next_id_i64();
    let sql = format!(
        "INSERT INTO {outbox_table} (\
            id, event_id, source_service, event_name, schema_version, idempotency_key, \
            partition_key, entity_key, payload_json, occurred_at_ms, source_updated_at_ms, \
            status, attempts, max_attempts, next_attempt_at_ms, lease_owner, lease_until_ms, \
            last_error, created_at_ms, sent_at_ms, request_id, traceparent\
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'pending', 0, ?, ?, NULL, 0, NULL, ?, NULL, ?, ?)"
    );
    let values = vec![
        Value::from(id),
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
        Value::from(record.request_id.clone()),
        Value::from(record.traceparent.clone()),
    ];
    db.execute_raw(statement(backend, &sql, values))
        .await
        .map_err(|err| DomainEventError::store("insert_outbox", err))?;

    let select_sql = format!("SELECT {OUTBOX_SELECT_COLS} FROM {outbox_table} WHERE event_id = ?");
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

async fn claim_outbox_sql(
    db: &DatabaseConnection,
    outbox_table: &str,
    owner: &str,
    now_ms: i64,
    lease_until_ms: i64,
    limit: u32,
) -> Result<Vec<QueryResult>, DbErr> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    let backend = db.get_database_backend();
    let dead_letter_sql = format!(
        "UPDATE {outbox_table} \
         SET status = ?, lease_owner = NULL, lease_until_ms = 0, \
             last_error = COALESCE(last_error, ?) \
         WHERE status = ? AND lease_until_ms <= ? AND attempts >= max_attempts"
    );
    db.execute_raw(statement(
        backend,
        &dead_letter_sql,
        vec![
            Value::from("dead_letter"),
            Value::from("max delivery attempts exhausted after lease expiry"),
            Value::from("pending"),
            Value::from(now_ms),
        ],
    ))
    .await?;

    let cand_sql = format!(
        "SELECT id FROM {outbox_table} \
         WHERE status = ? AND next_attempt_at_ms <= ? AND lease_until_ms <= ? \
           AND attempts < max_attempts \
         ORDER BY id LIMIT ?"
    );
    let cand_vals = vec![
        Value::from("pending"),
        Value::from(now_ms),
        Value::from(now_ms),
        Value::from(i64::from(limit)),
    ];
    let rows = db
        .query_all_raw(statement(backend, &cand_sql, cand_vals))
        .await?;
    let ids: Vec<Value> = rows
        .iter()
        .map(|row| row.try_get_by_index::<i64>(0).map(Value::from))
        .collect::<Result<_, _>>()?;
    if ids.is_empty() {
        return Ok(Vec::new());
    }

    let update_sql = format!(
        "UPDATE {outbox_table} \
         SET lease_owner = ?, lease_until_ms = ?, attempts = attempts + 1 \
         WHERE status = ? AND next_attempt_at_ms <= ? AND lease_until_ms <= ? \
           AND attempts < max_attempts AND id IN ({})",
        placeholders(ids.len())
    );
    let mut update_vals = Vec::with_capacity(5 + ids.len());
    update_vals.push(Value::from(owner));
    update_vals.push(Value::from(lease_until_ms));
    update_vals.push(Value::from("pending"));
    update_vals.push(Value::from(now_ms));
    update_vals.push(Value::from(now_ms));
    update_vals.extend(ids);
    let updated = db
        .execute_raw(statement(backend, &update_sql, update_vals))
        .await?;
    if updated.rows_affected() == 0 {
        return Ok(Vec::new());
    }

    let read_sql = format!(
        "SELECT {OUTBOX_SELECT_COLS} FROM {outbox_table} \
         WHERE status = ? AND lease_owner = ? ORDER BY id"
    );
    db.query_all_raw(statement(
        backend,
        &read_sql,
        vec![Value::from("pending"), Value::from(owner)],
    ))
    .await
}

async fn surrender_leases_sql(
    db: &DatabaseConnection,
    outbox_table: &str,
    owner: &str,
) -> Result<u64, DbErr> {
    let sql = format!(
        "UPDATE {outbox_table} \
         SET lease_owner = NULL, lease_until_ms = ?, \
             attempts = CASE WHEN attempts > 0 THEN attempts - 1 ELSE 0 END \
         WHERE status = ? AND lease_owner = ?"
    );
    let result = db
        .execute_raw(statement(
            db.get_database_backend(),
            &sql,
            vec![
                Value::from(0_i64),
                Value::from("pending"),
                Value::from(owner),
            ],
        ))
        .await?;
    Ok(result.rows_affected())
}
