//! Fly 操作审计日志页的 SeaORM / AuditLogStore 数据面：通过 [`AuditLogStore`] 读取审计日志，支持自定义 Store 与自定义 [`AuditTables`]。

use crate::seaorm::audit::history::{
    AuditLogActor, AuditLogCursor, AuditLogEntry, AuditLogOrder, AuditLogQuery, AuditLogStore,
    AuditTables, AuditTablesError, SqlAuditLogStore,
};
use crate::seaorm::audit::DateTimeUtc;
use crate::seaorm::sea_orm::DatabaseConnection;
use kxed_livecell::fly::ops::{
    AuditLogFilter, AuditLogRecord, AuditLogSort, AuditLogSortColumn, AuditLogSource,
};
use kxed_livecell::fly::sdui::{ComponentFuture, SortDirection};
use kxed_livecell::fly::{ResourceError, ResourceErrorKind};
use std::sync::Arc;

/// 基于 [`AuditLogStore`] 的只读审计日志数据源（默认封装 [`SqlAuditLogStore`]）。
#[derive(Clone)]
pub struct SeaOrmAuditLog {
    store: Arc<dyn AuditLogStore>,
}

impl SeaOrmAuditLog {
    pub fn new(db: DatabaseConnection) -> Self {
        Self::with_tables(db, AuditTables::default())
    }

    /// 使用自定义 [`AuditTables`] 构造 SQL 审计日志数据源。
    pub fn with_tables(db: DatabaseConnection, tables: AuditTables) -> Self {
        Self::with_store(Arc::new(SqlAuditLogStore::new(db, tables)))
    }

    /// 按统一表前缀构造 SQL 审计日志数据源（如 `"app"` -> `app_audit_log`）。
    pub fn with_table_prefix(
        db: DatabaseConnection,
        prefix: &str,
    ) -> Result<Self, AuditTablesError> {
        Ok(Self::with_tables(db, AuditTables::with_prefix(prefix)?))
    }

    /// 注入自定义 [`AuditLogStore`] 实现。
    pub fn with_store(store: Arc<dyn AuditLogStore>) -> Self {
        Self { store }
    }

    pub(super) fn install_default(
        context: &kxed_core::plugin::PluginRun,
    ) -> kxed_core::plugin::PluginResult {
        if context
            .app_state()
            .get::<Arc<dyn AuditLogSource>>()
            .is_none()
        {
            if let Some(store) = context.app_state().get::<Arc<dyn AuditLogStore>>() {
                let src: Arc<dyn AuditLogSource> = Arc::new(Self::with_store((*store).clone()));
                context.provide(src)?;
                return Ok(());
            }
            if let Ok(conn) = context.require_state::<DatabaseConnection>() {
                let tables = context
                    .app_state()
                    .get::<AuditTables>()
                    .map(|tables| (*tables).clone())
                    .unwrap_or_default();
                let store: Arc<dyn AuditLogStore> =
                    Arc::new(SqlAuditLogStore::new((*conn).clone(), tables));
                if context
                    .app_state()
                    .get::<Arc<dyn AuditLogStore>>()
                    .is_none()
                {
                    context.provide(store.clone())?;
                }
                let src: Arc<dyn AuditLogSource> = Arc::new(Self::with_store(store));
                context.provide(src)?;
            }
        }
        Ok(())
    }
}

impl AuditLogSource for SeaOrmAuditLog {
    fn entries(
        &self,
        filter: &AuditLogFilter,
        before: Option<i64>,
        limit: usize,
    ) -> ComponentFuture<'_, Result<Vec<AuditLogRecord>, ResourceError>> {
        let query = build_query(filter, None, None, before, limit);
        Box::pin(async move {
            let query = query?;
            let rows = self
                .store
                .query(query)
                .await
                .map_err(|_| ResourceError::operation(ResourceErrorKind::Failed))?;
            Ok(rows.into_iter().map(convert).collect())
        })
    }

    fn entries_sorted<'a>(
        &'a self,
        filter: &'a AuditLogFilter,
        sort: Option<AuditLogSort>,
        cursor: Option<&'a str>,
        limit: usize,
    ) -> ComponentFuture<'a, Result<Vec<AuditLogRecord>, ResourceError>> {
        let sort = sort.unwrap_or_default();
        let order = match (sort.column, sort.direction) {
            (AuditLogSortColumn::CreatedAt, SortDirection::Descending) => {
                AuditLogOrder::CreatedAtDesc
            }
            (AuditLogSortColumn::CreatedAt, SortDirection::Ascending) => {
                AuditLogOrder::CreatedAtAsc
            }
            (AuditLogSortColumn::Id, SortDirection::Descending) => AuditLogOrder::IdDesc,
            (AuditLogSortColumn::Id, SortDirection::Ascending) => AuditLogOrder::IdAsc,
        };
        let parsed_cursor = cursor.map(|raw| parse_cursor(sort.column, raw)).transpose();
        let query =
            parsed_cursor.and_then(|cursor| build_query(filter, Some(order), cursor, None, limit));
        Box::pin(async move {
            let query = query?;
            let rows = self
                .store
                .query(query)
                .await
                .map_err(|_| ResourceError::operation(ResourceErrorKind::Failed))?;
            Ok(rows.into_iter().map(convert).collect())
        })
    }

    fn entry(&self, id: i64) -> ComponentFuture<'_, Result<Option<AuditLogRecord>, ResourceError>> {
        Box::pin(async move {
            let found = self
                .store
                .find_by_id(id)
                .await
                .map_err(|_| ResourceError::operation(ResourceErrorKind::Failed))?;
            Ok(found.map(convert))
        })
    }
}

fn parse_utc(text: &str) -> Result<DateTimeUtc, ResourceError> {
    // 归一到 UTC：SQLite 按文本比较时刻，带非零偏移的边界会比错。
    DateTimeUtc::parse(text, &time::format_description::well_known::Rfc3339)
        .map(|at| DateTimeUtc::from(at.0.to_offset(time::UtcOffset::UTC)))
        .map_err(|_| ResourceError::operation(ResourceErrorKind::Invalid))
}

fn parse_cursor(column: AuditLogSortColumn, raw: &str) -> Result<AuditLogCursor, ResourceError> {
    match column {
        AuditLogSortColumn::CreatedAt => {
            if let Some((ts, id)) = raw.split_once('|') {
                let created_at = parse_utc(ts)?;
                let id = id
                    .parse::<i64>()
                    .map_err(|_| ResourceError::operation(ResourceErrorKind::Invalid))?;
                Ok(AuditLogCursor::CreatedAt { created_at, id })
            } else {
                // 兼容既有纯数字 id 游标，避免存量翻页链接直接报 422。
                let id = raw
                    .parse::<i64>()
                    .map_err(|_| ResourceError::operation(ResourceErrorKind::Invalid))?;
                Ok(AuditLogCursor::Id(id))
            }
        }
        AuditLogSortColumn::Id => raw
            .parse::<i64>()
            .map(AuditLogCursor::Id)
            .map_err(|_| ResourceError::operation(ResourceErrorKind::Invalid)),
    }
}

fn build_query(
    filter: &AuditLogFilter,
    order: Option<AuditLogOrder>,
    cursor: Option<AuditLogCursor>,
    before_id: Option<i64>,
    limit: usize,
) -> Result<AuditLogQuery, ResourceError> {
    let created_from = filter.created_from.as_deref().map(parse_utc).transpose()?;
    let created_to = filter.created_to.as_deref().map(parse_utc).transpose()?;
    Ok(AuditLogQuery {
        kind: filter.kind.clone(),
        exclude_kinds: filter.exclude_kinds.clone(),
        subjects: filter.entities.clone(),
        exclude_subjects: Vec::new(),
        subject_id: filter.subject_id.clone(),
        actions: filter.actions.clone(),
        search: filter.search.clone(),
        tenant_id: None,
        actors: filter
            .actors
            .iter()
            .map(|actor| AuditLogActor {
                actor_type: actor.actor_type.clone(),
                actor_id: actor.actor_id.clone(),
            })
            .collect(),
        request_id: filter.request_id.clone(),
        payload_filters: Vec::new(),
        created_from,
        created_to,
        before_id,
        limit: Some(limit as u64),
        order_by_created_at_desc: false,
        order,
        cursor,
    })
}

fn convert(entry: AuditLogEntry) -> AuditLogRecord {
    let created_at = entry
        .created_at
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_else(|_| entry.created_at.to_string());
    AuditLogRecord {
        id: entry.id,
        kind: entry.kind,
        entity: entry.subject,
        subject_id: entry.subject_id,
        tenant_id: entry.tenant_id,
        action: entry.action,
        changes: entry.changes,
        actor_type: entry.actor_type,
        actor_id: entry.actor_id,
        created_at,
    }
}

#[cfg(all(test, feature = "seaorm-sqlite"))]
mod tests;
