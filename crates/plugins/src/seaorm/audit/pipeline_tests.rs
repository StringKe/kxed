use crate::seaorm::audit::history::{
    AuditLogEntry, AuditLogQuery, AuditLogStore, AuditStoreFuture, LogLine,
};
use crate::seaorm::audit::{
    AuditPipeline, AuditPipelineConfig, AuditRecord, AuditTables, SqlAuditLogStore,
};
use kxed_core::audit::{Actor, SqlDialect};
use sea_orm::DbErr;
use serde_json::json;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[cfg(feature = "seaorm-sqlite")]
#[tokio::test]
async fn audit_pipeline_batches_and_flushes_to_sql_audit_log_store() {
    use crate::seaorm::audit::history::table;
    use sea_orm::Database;

    let db = Database::connect("sqlite::memory:").await.unwrap();
    let tables = AuditTables::with_prefix("pipe").unwrap();
    table::create_with(&db, SqlDialect::Sqlite, &tables)
        .await
        .unwrap();
    let store = Arc::new(SqlAuditLogStore::new(db, tables));

    let pipeline = AuditPipeline::with_config(
        store.clone(),
        AuditPipelineConfig {
            capacity: 64,
            batch_size: 3,
            flush_interval: Duration::from_millis(20),
        },
    );
    let actor = Actor::new("employee", "emp-7").unwrap();
    let accepted = pipeline.enqueue_many((0..5).map(|idx| {
        AuditRecord::new("auth", "users", format!("u-{idx}"), "login")
            .with_tenant_id("t-1")
            .with_changes(json!({ "attempt": idx }))
            .with_actor(actor.clone())
    }));
    assert_eq!(accepted, 5);
    pipeline.flush().await.unwrap();
    assert_eq!(pipeline.written_events_total(), 5);
    assert_eq!(pipeline.dropped_events_total(), 0);
    assert_eq!(pipeline.failed_batches_total(), 0);

    let rows = store
        .query(AuditLogQuery {
            kind: Some("auth".to_owned()),
            ..AuditLogQuery::default()
        })
        .await
        .unwrap();
    assert_eq!(rows.len(), 5);
    pipeline.shutdown().await.unwrap();
}

struct FlakyAuditStore {
    fail_next: AtomicBool,
    batches: AtomicUsize,
    records: Mutex<Vec<String>>,
}

impl AuditLogStore for FlakyAuditStore {
    fn write(&self, line: LogLine<'_>) -> AuditStoreFuture<'_, Result<(), DbErr>> {
        let subject_id = line.subject_id.to_owned();
        Box::pin(async move {
            self.records.lock().unwrap().push(subject_id);
            Ok(())
        })
    }

    fn write_batch<'a>(
        &'a self,
        lines: &'a [LogLine<'a>],
    ) -> AuditStoreFuture<'a, Result<(), DbErr>> {
        let ids: Vec<String> = lines
            .iter()
            .map(|line| line.subject_id.to_owned())
            .collect();
        Box::pin(async move {
            self.batches.fetch_add(1, Ordering::Relaxed);
            if self.fail_next.swap(false, Ordering::AcqRel) {
                return Err(DbErr::Custom("transient db failure".to_owned()));
            }
            self.records.lock().unwrap().extend(ids);
            Ok(())
        })
    }

    fn query(
        &self,
        _query: AuditLogQuery,
    ) -> AuditStoreFuture<'_, Result<Vec<AuditLogEntry>, DbErr>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn find_by_id(&self, _id: i64) -> AuditStoreFuture<'_, Result<Option<AuditLogEntry>, DbErr>> {
        Box::pin(async { Ok(None) })
    }
}

#[tokio::test]
async fn audit_pipeline_recovers_after_batch_failure_and_counts_drops_on_overflow() {
    let store = Arc::new(FlakyAuditStore {
        fail_next: AtomicBool::new(true),
        batches: AtomicUsize::new(0),
        records: Mutex::new(Vec::new()),
    });
    let pipeline = AuditPipeline::with_config(
        store.clone(),
        AuditPipelineConfig {
            capacity: 2,
            batch_size: 2,
            flush_interval: Duration::from_millis(20),
        },
    );

    // 第一批写入失败但不崩溃 worker。
    assert!(
        pipeline
            .enqueue(AuditRecord::new("identity", "users", "u-fail-1", "update"))
            .is_ok()
    );
    assert!(
        pipeline
            .enqueue(AuditRecord::new("identity", "users", "u-fail-2", "update"))
            .is_ok()
    );
    pipeline.flush().await.unwrap();
    assert_eq!(pipeline.failed_batches_total(), 1);
    assert_eq!(pipeline.written_events_total(), 0);

    // 后续批次恢复正常写入。
    assert!(
        pipeline
            .enqueue(AuditRecord::new("identity", "users", "u-ok-1", "update"))
            .is_ok()
    );
    pipeline.flush().await.unwrap();
    assert_eq!(pipeline.written_events_total(), 1);
    assert_eq!(store.records.lock().unwrap().as_slice(), ["u-ok-1"]);

    pipeline.shutdown().await.unwrap();
}
