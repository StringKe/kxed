mod blocking;
mod claim;
mod cleanup;
mod cleanup_lease;
mod trait_impl;

use crate::domain_events::error::DomainEventError;
use crate::domain_events::store::effective_ordering_key;
use crate::domain_events::store::partition_migration::verify_partition_index_definition;
use crate::domain_events::store::schema::{self, DOMAIN_OUTBOX_TABLE, probes};
use crate::domain_events::store::sql_inbox::execute_inbox_tx_sql;
use crate::domain_events::store::sql_query::{OUTBOX_SELECT_COLS, decode_outbox_row};
use crate::domain_events::tables::DomainEventTables;
use crate::domain_events::types::{
    DomainEventEnvelope, InboxOutcome, NewOutboxRecord, OutboxRecord, VersionedKey,
};
use crate::outbox::sql::DueScanWindow;
use crate::seaorm::sql::statement;
use crate::seaorm::{dialect, schema_current};
use claim::{claim_outbox_sql, release_claimed_leases_sql, surrender_leases_sql};
use futures_util::future::BoxFuture;
use kxed_core::AppErr;
use kxed_core::database::{TableNameError, validate_table_name};
use parking_lot::Mutex as SyncMutex;
use sea_orm::{ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbErr, Value};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// 基于 SeaORM 的跨方言（SQLite / PG / MySQL / TiDB）领域事件存储。
#[derive(Clone, Debug)]
pub struct SqlDomainEventStore {
    db: DatabaseConnection,
    tables: DomainEventTables,
    due_scan: Arc<DueScanWindow>,
    partition_index_ready: Arc<AtomicBool>,
    outbox_cleanup_cursor: Arc<SyncMutex<Option<i64>>>,
    watermark_cleanup_cursor: Arc<SyncMutex<Option<(String, String)>>>,
}

impl SqlDomainEventStore {
    pub fn new(db: DatabaseConnection) -> Self {
        Self {
            db,
            tables: DomainEventTables::default(),
            due_scan: Arc::default(),
            partition_index_ready: Arc::new(AtomicBool::new(false)),
            outbox_cleanup_cursor: Arc::new(SyncMutex::new(None)),
            watermark_cleanup_cursor: Arc::new(SyncMutex::new(None)),
        }
    }

    /// 绑定自定义物理表名（逐表覆写并校验合法性与互异性）。
    pub fn with_tables(mut self, tables: DomainEventTables) -> Result<Self, TableNameError> {
        tables.validate()?;
        self.tables = tables;
        self.due_scan = Arc::default();
        self.partition_index_ready = Arc::new(AtomicBool::new(false));
        self.outbox_cleanup_cursor = Arc::new(SyncMutex::new(None));
        self.watermark_cleanup_cursor = Arc::new(SyncMutex::new(None));
        Ok(self)
    }

    /// 按统一前缀生成领域事件物理表名（`<prefix>_domain_outbox` / `<prefix>_domain_inbox` / `<prefix>_domain_watermark`）。
    pub fn with_table_prefix(self, prefix: impl AsRef<str>) -> Result<Self, TableNameError> {
        self.with_tables(DomainEventTables::with_prefix(prefix.as_ref())?)
    }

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
        if schema_current(db, &probes(tables), &[] as &[&str]).await? {
            schema::ensure_missing(db, &schema::specs(tables)).await?;
            let dialect = dialect(db).await?;
            return crate::domain_events::store::schema::ensure_comments(db, dialect, tables).await;
        }
        schema::create(db, dialect(db).await?, tables).await
    }

    /// 使用当前 store 绑定的表名配置幂等建表与索引。
    pub async fn migrate_tables(&self) -> Result<(), DbErr> {
        Self::migrate_with_tables(&self.db, &self.tables).await
    }

    /// 探测三张托管表、列与同键顺序索引是否就绪（只读检查，不在启动期执行 DDL）。
    pub async fn check_tables(&self) -> Result<(), DomainEventError> {
        for sql in probes(&self.tables) {
            self.db
                .query_one_raw(statement(self.db.get_database_backend(), &sql, vec![]))
                .await
                .map_err(|err| DomainEventError::store("check_tables", err))?;
        }
        self.ensure_partition_index_ready().await
    }

    pub(super) async fn ensure_partition_index_ready(&self) -> Result<(), DomainEventError> {
        if self.partition_index_ready.load(Ordering::Acquire) {
            return Ok(());
        }
        let [_, _, _, _, partition, _] = schema::specs(&self.tables);
        verify_partition_index_definition(&self.db, &partition)
            .await
            .map_err(|err| DomainEventError::store("check_partition_index", err))?;
        self.partition_index_ready.store(true, Ordering::Release);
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
    insert_outbox_batch_in_tx_with_table(db, outbox_table, std::slice::from_ref(record)).await?;

    let backend = db.get_database_backend();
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

/// 单条语句写入的行数上限：每行 16 个绑定值，SQLite 一条语句最多 32766 个。
const OUTBOX_INSERT_CHUNK: usize = 500;

/// 在调用方事务内把一批事件写入默认 Outbox 表。每 500 条一条语句，不读回写入的行。
/// 任意一条失败时返回错误，由调用方回滚事务。
pub async fn insert_outbox_batch_in_tx<C: ConnectionTrait>(
    db: &C,
    records: &[NewOutboxRecord],
) -> Result<(), DomainEventError> {
    insert_outbox_batch_in_tx_with_table(db, DOMAIN_OUTBOX_TABLE, records).await
}

/// 同 [`insert_outbox_batch_in_tx`]，写入指定的 Outbox 表。
pub async fn insert_outbox_batch_in_tx_with_table<C: ConnectionTrait>(
    db: &C,
    outbox_table: &str,
    records: &[NewOutboxRecord],
) -> Result<(), DomainEventError> {
    validate_table_name(outbox_table)
        .map_err(|err| DomainEventError::InvalidArgument(err.to_string()))?;
    let backend = db.get_database_backend();
    for chunk in records.chunks(OUTBOX_INSERT_CHUNK) {
        let rows = vec![
            "(?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'pending', 0, ?, ?, NULL, 0, NULL, ?, NULL, ?, ?)";
            chunk.len()
        ]
        .join(", ");
        let sql = format!(
            "INSERT INTO {outbox_table} (\
                id, event_id, source_service, event_name, schema_version, idempotency_key, \
                partition_key, entity_key, payload_json, occurred_at_ms, source_updated_at_ms, \
                status, attempts, max_attempts, next_attempt_at_ms, lease_owner, lease_until_ms, \
                last_error, created_at_ms, sent_at_ms, request_id, traceparent\
            ) VALUES {rows}"
        );
        let values = chunk.iter().flat_map(outbox_insert_values).collect();
        db.execute_raw(statement(backend, &sql, values))
            .await
            .map_err(|err| DomainEventError::store("insert_outbox", err))?;
    }
    Ok(())
}

/// `partition_key` 列定义为 `VARCHAR(128)`；超长回退实体键（129..=255 字符）保留在 `entity_key` 中，不截断、不报错。
pub(super) const PARTITION_KEY_MAX_CHARS: usize = 128;

fn normalized_partition_key_for_column(record: &NewOutboxRecord) -> String {
    if !record.partition_key.trim().is_empty() {
        return record.partition_key.clone();
    }
    let effective = effective_ordering_key(
        &record.partition_key,
        record.entity_key.as_deref(),
        &record.event_id,
    );
    if effective.chars().count() <= PARTITION_KEY_MAX_CHARS {
        effective.to_owned()
    } else {
        String::new()
    }
}

fn outbox_insert_values(record: &NewOutboxRecord) -> [Value; 16] {
    let partition_key = normalized_partition_key_for_column(record);
    [
        Value::from(kxed_utils::id::next_id_i64()),
        Value::from(record.event_id.clone()),
        Value::from(record.source_service.clone()),
        Value::from(record.event_name.clone()),
        Value::from(i32::try_from(record.schema_version).unwrap_or(i32::MAX)),
        Value::from(record.idempotency_key.clone()),
        Value::from(partition_key),
        Value::from(record.entity_key.clone()),
        Value::from(record.payload_json.clone()),
        Value::from(record.occurred_at_ms),
        Value::from(record.source_updated_at_ms),
        Value::from(i32::try_from(record.max_attempts).unwrap_or(i32::MAX)),
        Value::from(record.created_at_ms),
        Value::from(record.created_at_ms),
        Value::from(record.request_id.clone()),
        Value::from(record.traceparent.clone()),
    ]
}
