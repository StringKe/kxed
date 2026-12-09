//! 内置 SQL 授权审计接收器（[`SqlAuthzAuditSink`]）：将 `authz_decision` 与 `authz_change`
//! 全量持久化到标准 `kxed_audit_log` 表，支持同事务写入 `authz_change`、SeaORM 迁移与按类型查询。

use crate::auth::engine::audit::AuthzAuditSink;
use crate::seaorm::audit::__private::{write_log, LogLine};
use kxed_core::audit::{
    Actor, AuthzChangeEvent, AuthzDecisionEvent, AuthzDecisionOutcome, AUDIT_KIND_AUTHZ_CHANGE,
    AUDIT_KIND_AUTHZ_DECISION,
};
use kxed_core::auth::AuthzError;
use parking_lot::Mutex;
use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, Statement, Value as SeaValue};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

/// 授权审计写入的标准表名（与 `#[audit(history)]`、`AuthPlugin::with_audit_log` 共用 `kxed_audit_log`）。
pub const AUTHZ_AUDIT_LOG_TABLE: &str = "kxed_audit_log";

/// 授权审计异步写入队列默认容量（有界背压，防止慢查询或高 QPS 下无限堆积导致 OOM）。
pub const DEFAULT_AUDIT_QUEUE_CAPACITY: usize = 4096;

/// 持久化后的单条授权审计记录视图。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthzAuditRow {
    pub id: i64,
    pub kind: String,
    pub subject: String,
    pub subject_id: String,
    pub tenant_id: String,
    pub action: String,
    pub changes_json: String,
    pub actor_type: String,
    pub actor_id: String,
}

enum AuditCommand {
    Decision(AuthzDecisionEvent),
    Change(AuthzChangeEvent),
    Flush(oneshot::Sender<()>),
}

struct AuditWorker {
    tx: mpsc::Sender<AuditCommand>,
    handle: JoinHandle<()>,
}

struct AuditSinkInner {
    db: DatabaseConnection,
    capacity: usize,
    worker: Mutex<Option<AuditWorker>>,
    dropped_events: AtomicU64,
}

impl Drop for AuditSinkInner {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.get_mut().take() {
            // 关闭发送端，让后台 worker 将通道中已入队事件全部落库后自然退出，避免截断或孤儿泄漏。
            drop(worker.tx);
            drop(worker.handle);
        }
    }
}

/// 基于 SeaORM 的内置授权审计接收器（落库 `kxed_audit_log`）。
///
/// - 实现 [`AuthzAuditSink`]：同步接口通过有界有序后台队列异步落库（不阻塞授权热路径），
///   队列满时显式记录错误日志并递增丢弃计数（可通过 [`Self::dropped_events`] 观测），
///   并提供 [`SqlAuthzAuditSink::flush`] / [`SqlAuthzAuditSink::shutdown`] 等待全部已入队事件提交；
/// - 提供 [`SqlAuthzAuditSink::record_change_on`] 供 [`crate::auth::engine::SqlEntityStore`] 在写事务内同事务落库 `authz_change`；
/// - 提供 `query_decisions` / `query_changes` 查询方法。
#[derive(Clone)]
pub struct SqlAuthzAuditSink {
    inner: Arc<AuditSinkInner>,
}

impl SqlAuthzAuditSink {
    pub fn new(db: DatabaseConnection) -> Self {
        Self::with_capacity(db, DEFAULT_AUDIT_QUEUE_CAPACITY)
    }

    /// 使用指定有界队列容量创建授权审计接收器（最小为 `1`）。
    pub fn with_capacity(db: DatabaseConnection, capacity: usize) -> Self {
        let sink = Self {
            inner: Arc::new(AuditSinkInner {
                db,
                capacity: capacity.max(1),
                worker: Mutex::new(None),
                dropped_events: AtomicU64::new(0),
            }),
        };
        sink.ensure_worker();
        sink
    }

    /// 返回因队列已满、worker 通道关闭或缺少 Tokio 运行时而丢弃的审计事件总数。
    pub fn dropped_events(&self) -> u64 {
        self.inner.dropped_events.load(Ordering::Relaxed)
    }

    /// 幂等建表（与 `audit::history_migrations()` 创建同一 `kxed_audit_log` 表）。
    pub async fn ensure_schema(&self) -> Result<(), AuthzError> {
        let dialect = crate::seaorm::dialect(&self.inner.db)
            .await
            .map_err(|err| AuthzError::Unavailable(format!("detect sql dialect failed: {err}")))?;
        let (id, options) = crate::seaorm::sql::auto_increment_pk(dialect);
        let changes_col = if dialect.is_mysql_family() {
            "changes MEDIUMTEXT NOT NULL"
        } else {
            "changes TEXT NOT NULL"
        };
        let ts_col = kxed_core::audit::timestamp_type(dialect);
        let inline_idx = if dialect.is_mysql_family() {
            ", INDEX kxed_audit_log_subject (kind, subject, tenant_id, subject_id, created_at)"
        } else {
            ""
        };
        let mut stmts = vec![format!(
            "CREATE TABLE IF NOT EXISTS {AUTHZ_AUDIT_LOG_TABLE} (\
                {id}, \
                kind VARCHAR(16) NOT NULL, \
                subject VARCHAR(64) NOT NULL, \
                subject_id VARCHAR(255) NOT NULL, \
                tenant_id VARCHAR(255) NOT NULL, \
                action VARCHAR(32) NOT NULL, \
                {changes_col}, \
                actor_type VARCHAR(64) NOT NULL, \
                actor_id VARCHAR(255) NOT NULL, \
                created_at {ts_col} NOT NULL\
                {inline_idx}\
            ){options}"
        )];
        if !dialect.is_mysql_family() {
            stmts.push(format!(
                "CREATE INDEX IF NOT EXISTS kxed_audit_log_subject ON {AUTHZ_AUDIT_LOG_TABLE} (kind, subject, tenant_id, subject_id, created_at)"
            ));
        }
        crate::seaorm::sql::execute_statements(&self.inner.db, &stmts)
            .await
            .map_err(|err| {
                AuthzError::Unavailable(format!("failed to create kxed_audit_log table: {err}"))
            })
    }

    fn ensure_worker(&self) -> Option<mpsc::Sender<AuditCommand>> {
        let mut guard = self.inner.worker.lock();
        if let Some(worker) = guard.as_ref() {
            if !worker.tx.is_closed() {
                return Some(worker.tx.clone());
            }
        }
        let runtime = tokio::runtime::Handle::try_current().ok()?;
        let (tx, mut rx) = mpsc::channel::<AuditCommand>(self.inner.capacity);
        let db = self.inner.db.clone();
        let handle = runtime.spawn(async move {
            while let Some(cmd) = rx.recv().await {
                match cmd {
                    AuditCommand::Decision(event) => {
                        if let Err(err) = Self::record_decision_on(&db, &event).await {
                            tracing::error!(
                                target: "kxed::audit::sql",
                                error = %err,
                                "failed to persist authz_decision event"
                            );
                        }
                    }
                    AuditCommand::Change(event) => {
                        if let Err(err) = Self::record_change_on(&db, &event).await {
                            tracing::error!(
                                target: "kxed::audit::sql",
                                error = %err,
                                "failed to persist authz_change event"
                            );
                        }
                    }
                    AuditCommand::Flush(done) => {
                        let _ = done.send(());
                    }
                }
            }
        });
        *guard = Some(AuditWorker {
            tx: tx.clone(),
            handle,
        });
        Some(tx)
    }

    fn enqueue(&self, cmd: AuditCommand, kind: &'static str) {
        let Some(tx) = self.ensure_worker() else {
            let dropped = self.inner.dropped_events.fetch_add(1, Ordering::Relaxed) + 1;
            tracing::error!(
                target: "kxed::audit::sql",
                kind,
                dropped,
                "SqlAuthzAuditSink called outside Tokio runtime; dropping audit event"
            );
            return;
        };
        match tx.try_send(cmd) {
            Ok(()) => {}
            Err(mpsc::error::TrySendError::Full(_)) => {
                let dropped = self.inner.dropped_events.fetch_add(1, Ordering::Relaxed) + 1;
                tracing::error!(
                    target: "kxed::audit::sql",
                    kind,
                    capacity = self.inner.capacity,
                    dropped,
                    "authz audit bounded queue is full; dropping event"
                );
            }
            Err(mpsc::error::TrySendError::Closed(_)) => {
                let dropped = self.inner.dropped_events.fetch_add(1, Ordering::Relaxed) + 1;
                tracing::error!(
                    target: "kxed::audit::sql",
                    kind,
                    dropped,
                    "authz audit worker channel closed; dropping event"
                );
            }
        }
    }

    /// 等待当前已入队的全部审计写入完成提交（供测试与优雅停机使用）。
    pub async fn flush(&self) -> Result<(), AuthzError> {
        let tx = {
            let guard = self.inner.worker.lock();
            guard.as_ref().map(|w| w.tx.clone())
        };
        let Some(tx) = tx else {
            return Ok(());
        };
        let (done_tx, done_rx) = oneshot::channel();
        if tx.send(AuditCommand::Flush(done_tx)).await.is_err() {
            return Err(AuthzError::Unavailable(
                "authz audit worker exited before flush".to_owned(),
            ));
        }
        done_rx.await.map_err(|_| {
            AuthzError::Unavailable("authz audit worker exited before flush".to_owned())
        })
    }

    /// 优雅停机：排空已入队审计事件、关闭通道并等待后台 worker 任务退出。
    pub async fn shutdown(&self) -> Result<(), AuthzError> {
        let worker = {
            let mut guard = self.inner.worker.lock();
            guard.take()
        };
        let Some(AuditWorker { tx, handle }) = worker else {
            return Ok(());
        };
        let (done_tx, done_rx) = oneshot::channel();
        let flush_res = if tx.send(AuditCommand::Flush(done_tx)).await.is_err() {
            Err(AuthzError::Unavailable(
                "authz audit worker exited before shutdown flush".to_owned(),
            ))
        } else {
            done_rx.await.map_err(|_| {
                AuthzError::Unavailable(
                    "authz audit worker exited before shutdown flush".to_owned(),
                )
            })
        };
        drop(tx);
        if let Err(err) = handle.await {
            tracing::error!(
                target: "kxed::audit::sql",
                error = %err,
                "authz audit worker task failed during shutdown"
            );
        }
        flush_res
    }

    /// 在指定连接或事务上写入一条 `authz_decision` 到 `kxed_audit_log`。
    pub async fn record_decision_on<C: ConnectionTrait>(
        conn: &C,
        event: &AuthzDecisionEvent,
    ) -> Result<(), AuthzError> {
        let changes = serde_json::to_value(event)
            .map_err(|err| AuthzError::Internal(format!("serialize authz_decision: {err}")))?;
        let action = match event.outcome {
            AuthzDecisionOutcome::Allow => "allow",
            AuthzDecisionOutcome::Deny => "deny",
            AuthzDecisionOutcome::EvaluationError => "evaluation_error",
        };
        let subject = truncate_ascii(
            event
                .resource_type
                .as_deref()
                .unwrap_or_else(|| event.principal.entity_type()),
            64,
        );
        let subject_id = truncate_ascii(
            &event
                .resource
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_else(|| event.principal.to_string()),
            255,
        );
        let actor = Actor::new(event.principal.entity_type(), event.principal.id())
            .unwrap_or_else(|_| Actor::system());
        let line = LogLine {
            kind: AUDIT_KIND_AUTHZ_DECISION,
            subject: &subject,
            subject_id: &subject_id,
            tenant_id: event.tenant.as_deref().unwrap_or(""),
            action,
            changes,
            actor: &actor,
        };
        write_log(conn, line)
            .await
            .map_err(|err| AuthzError::Unavailable(format!("insert authz_decision failed: {err}")))
    }

    /// 在指定连接或事务上写入一条 `authz_change` 到 `kxed_audit_log`（供 `SqlEntityStore` 同事务落库）。
    pub async fn record_change_on<C: ConnectionTrait>(
        conn: &C,
        event: &AuthzChangeEvent,
    ) -> Result<(), AuthzError> {
        let changes = serde_json::to_value(event)
            .map_err(|err| AuthzError::Internal(format!("serialize authz_change: {err}")))?;
        let action = serde_json::to_value(event.change_kind)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_else(|| format!("{:?}", event.change_kind));
        let subject = truncate_ascii(event.target.entity_type(), 64);
        let subject_id = truncate_ascii(&event.target.to_string(), 255);
        let actor = match event.actor_id.as_deref() {
            Some(id) => Actor::new(event.actor_type.as_str(), id).unwrap_or_else(|_| Actor::system()),
            None => Actor::system(),
        };
        let line = LogLine {
            kind: AUDIT_KIND_AUTHZ_CHANGE,
            subject: &subject,
            subject_id: &subject_id,
            tenant_id: "",
            action: &truncate_ascii(&action, 32),
            changes,
            actor: &actor,
        };
        write_log(conn, line)
            .await
            .map_err(|err| AuthzError::Unavailable(format!("insert authz_change failed: {err}")))
    }

    /// 直接异步写入一条 `authz_decision` 审计记录。
    pub async fn record_decision_async(&self, event: &AuthzDecisionEvent) -> Result<(), AuthzError> {
        Self::record_decision_on(&self.inner.db, event).await
    }

    /// 直接异步写入一条 `authz_change` 审计记录。
    pub async fn record_change_async(&self, event: &AuthzChangeEvent) -> Result<(), AuthzError> {
        Self::record_change_on(&self.inner.db, event).await
    }

    /// 按 `kind` 查询最近 `limit` 条审计原始行（按 `id ASC` 返回）。
    pub async fn query_by_kind(
        &self,
        kind: &str,
        limit: u64,
    ) -> Result<Vec<AuthzAuditRow>, AuthzError> {
        let backend = self.inner.db.get_database_backend();
        let p1 = placeholder(backend, 1);
        let p2 = placeholder(backend, 2);
        let sql = format!(
            "SELECT id, kind, subject, subject_id, tenant_id, action, changes, actor_type, actor_id \
             FROM {AUTHZ_AUDIT_LOG_TABLE} WHERE kind = {p1} ORDER BY id DESC LIMIT {p2}"
        );
        let rows = self
            .inner
            .db
            .query_all_raw(Statement::from_sql_and_values(
                backend,
                sql,
                vec![
                    SeaValue::from(kind.to_owned()),
                    SeaValue::from(limit.min(i64::MAX as u64) as i64),
                ],
            ))
            .await
            .map_err(|err| AuthzError::Unavailable(format!("query authz audit failed: {err}")))?;

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(AuthzAuditRow {
                id: row.try_get("", "id").unwrap_or(0),
                kind: row.try_get("", "kind").unwrap_or_default(),
                subject: row.try_get("", "subject").unwrap_or_default(),
                subject_id: row.try_get("", "subject_id").unwrap_or_default(),
                tenant_id: row.try_get("", "tenant_id").unwrap_or_default(),
                action: row.try_get("", "action").unwrap_or_default(),
                changes_json: row.try_get("", "changes").unwrap_or_default(),
                actor_type: row.try_get("", "actor_type").unwrap_or_default(),
                actor_id: row.try_get("", "actor_id").unwrap_or_default(),
            });
        }
        out.reverse();
        Ok(out)
    }

    /// 查询已落库的 `authz_decision` 事件列表。
    pub async fn query_decisions(
        &self,
        limit: u64,
    ) -> Result<Vec<AuthzDecisionEvent>, AuthzError> {
        let rows = self.query_by_kind(AUDIT_KIND_AUTHZ_DECISION, limit).await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let evt: AuthzDecisionEvent =
                serde_json::from_str(&row.changes_json).map_err(|err| {
                    AuthzError::Internal(format!("deserialize authz_decision payload: {err}"))
                })?;
            out.push(evt);
        }
        Ok(out)
    }

    /// 查询已落库的 `authz_change` 事件列表。
    pub async fn query_changes(&self, limit: u64) -> Result<Vec<AuthzChangeEvent>, AuthzError> {
        let rows = self.query_by_kind(AUDIT_KIND_AUTHZ_CHANGE, limit).await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let evt: AuthzChangeEvent = serde_json::from_str(&row.changes_json).map_err(|err| {
                AuthzError::Internal(format!("deserialize authz_change payload: {err}"))
            })?;
            out.push(evt);
        }
        Ok(out)
    }
}

impl AuthzAuditSink for SqlAuthzAuditSink {
    fn record_decision(&self, event: AuthzDecisionEvent) {
        self.enqueue(AuditCommand::Decision(event), AUDIT_KIND_AUTHZ_DECISION);
    }

    fn record_change(&self, event: AuthzChangeEvent) {
        self.enqueue(AuditCommand::Change(event), AUDIT_KIND_AUTHZ_CHANGE);
    }
}

fn placeholder(backend: DbBackend, idx: usize) -> String {
    match backend {
        DbBackend::Postgres => format!("${idx}"),
        _ => "?".to_owned(),
    }
}

fn truncate_ascii(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_owned();
    }
    let mut end = max_bytes;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_owned()
}

/// 返回授权审计依赖的 `kxed_audit_log` SeaORM 迁移集合（与 `seaorm::audit::history_migrations()` 同源）。
#[cfg(feature = "seaorm-migration")]
#[cfg_attr(docsrs, doc(cfg(feature = "seaorm-migration")))]
pub fn authz_audit_migrations() -> Vec<Box<dyn crate::seaorm::sea_orm_migration::MigrationTrait>> {
    crate::seaorm::audit::history_migrations()
}
