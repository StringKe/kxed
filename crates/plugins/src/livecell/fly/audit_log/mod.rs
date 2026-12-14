//! Fly 操作审计日志页的 SeaORM / AuditLogStore 数据面：通过 [`AuditLogStore`] 读取审计日志，支持自定义 Store 与自定义 [`AuditTables`]。

use crate::seaorm::audit::history::{
    AuditLogActor, AuditLogEntry, AuditLogQuery, AuditLogStore, AuditTables, AuditTablesError,
    SqlAuditLogStore,
};
use crate::seaorm::audit::DateTimeUtc;
use crate::seaorm::sea_orm::DatabaseConnection;
use kxed_livecell::fly::ops::{AuditLogFilter, AuditLogRecord, AuditLogSource};
use kxed_livecell::fly::sdui::ComponentFuture;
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
        let bound = |raw: &Option<String>| {
            raw.as_deref()
                .map(|text| {
                    // 归一到 UTC：SQLite 按文本比较时刻，带非零偏移的边界会比错。
                    DateTimeUtc::parse(text, &time::format_description::well_known::Rfc3339)
                        .map(|at| DateTimeUtc::from(at.0.to_offset(time::UtcOffset::UTC)))
                        .map_err(|_| ResourceError::operation(ResourceErrorKind::Invalid))
                })
                .transpose()
        };
        let range =
            bound(&filter.created_from).and_then(|from| Ok((from, bound(&filter.created_to)?)));
        let query = range.map(|(created_from, created_to)| AuditLogQuery {
            kind: filter.kind.clone(),
            exclude_kinds: filter.exclude_kinds.clone(),
            subjects: filter.entities.clone(),
            subject_id: filter.subject_id.clone(),
            tenant_id: None,
            actors: filter
                .actors
                .iter()
                .map(|actor| AuditLogActor {
                    actor_type: actor.actor_type.clone(),
                    actor_id: actor.actor_id.clone(),
                })
                .collect(),
            created_from,
            created_to,
            before_id: before,
            limit: Some(limit as u64),
            order_by_created_at_desc: false,
        });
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
