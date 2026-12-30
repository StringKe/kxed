//! SQL `EntityStore` 后端（基于 SeaORM，全表接入标准 9 列审计字段与独立 `metadata_json` 列）。

mod admin;
mod comments;
mod delta_apply;
mod delta_sql;
mod edges_policies;
mod entities;
mod manifests;
mod queries;
mod revision;
mod schema;
mod store_impl;
mod sync_state;
mod tables;
mod template_links;
mod templates;
mod templates_delta;
#[cfg(test)]
mod tests;
mod tx;

pub use tables::{
    AUTH_EDGES_TABLE, AUTH_ENTITIES_TABLE, AUTH_MANIFESTS_TABLE, AUTH_POLICIES_TABLE,
    AUTH_POLICY_TEMPLATES_TABLE, AUTH_SYNC_STATE_TABLE, AUTH_TEMPLATE_LINKS_TABLE, AuthzTables,
    AuthzTablesError,
};

use crate::auth::engine::audit::{AuthzAuditSink, TracingAuthzAuditSink};
use crate::auth::engine::audit_sql::SqlAuthzAuditSink;
use crate::seaorm::audit::history::AuditTables;
use kxed_core::auth::AuthzError;
use sea_orm::DatabaseConnection;
use std::sync::Arc;

/// 基于 SeaORM 的权威 SQL `EntityStore`（支持 SQLite / PostgreSQL / MySQL）。
/// 实体、边、策略与模板链接表均包含标准 9 列审计字段，清单独立落库于专用清单表。
pub struct SqlEntityStore {
    pub(super) db: DatabaseConnection,
    pub(super) tables: AuthzTables,
    pub(super) audit: Arc<dyn AuthzAuditSink>,
    pub(super) audit_tables: Option<AuditTables>,
}

impl SqlEntityStore {
    pub fn new(db: DatabaseConnection) -> Self {
        Self {
            db,
            tables: AuthzTables::default(),
            audit: Arc::new(TracingAuthzAuditSink),
            audit_tables: None,
        }
    }

    /// 使用自定义 [`AuthzTables`] 构造 SQL `EntityStore`。
    pub fn new_with_tables(
        db: DatabaseConnection,
        tables: AuthzTables,
    ) -> Result<Self, AuthzError> {
        tables
            .validate()
            .map_err(|err| AuthzError::Internal(err.to_string()))?;
        Ok(Self {
            db,
            tables,
            audit: Arc::new(TracingAuthzAuditSink),
            audit_tables: None,
        })
    }

    /// 覆写当前存储使用的表名配置。
    pub fn with_tables(mut self, tables: AuthzTables) -> Result<Self, AuthzError> {
        tables
            .validate()
            .map_err(|err| AuthzError::Internal(err.to_string()))?;
        self.tables = tables;
        Ok(self)
    }

    /// 返回当前存储绑定的表名配置。
    pub fn tables(&self) -> &AuthzTables {
        &self.tables
    }

    pub fn with_audit_sink(mut self, audit: Arc<dyn AuthzAuditSink>) -> Self {
        self.audit = audit;
        self
    }

    /// 绑定内置 [`SqlAuthzAuditSink`]：所有 `authz_change` 变更事件将在**同一 SQL 事务内**
    /// 写入该接收器配置的审计日志表，事务回滚时审计记录同步回滚。
    pub fn with_sql_audit_sink(mut self, sink: Arc<SqlAuthzAuditSink>) -> Self {
        self.audit_tables = Some(sink.tables().clone());
        self.audit = sink;
        self
    }

    /// 返回底层 SeaORM 连接句柄。
    pub fn db(&self) -> &DatabaseConnection {
        &self.db
    }
}
