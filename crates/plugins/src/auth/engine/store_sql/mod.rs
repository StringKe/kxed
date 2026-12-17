//! SQL `EntityStore` 后端（基于 SeaORM，全表接入标准 9 列审计字段与独立 `metadata_json` 列）。

mod admin;
mod delta_apply;
mod delta_sql;
mod edges_policies;
mod entities;
mod queries;
mod schema;
mod sync_state;
mod tables;
#[cfg(test)]
mod tests;
mod tx;

pub use tables::{
    AuthzTables, AuthzTablesError, AUTH_EDGES_TABLE, AUTH_ENTITIES_TABLE, AUTH_POLICIES_TABLE,
    AUTH_SYNC_STATE_TABLE,
};

use crate::auth::engine::audit::{AuthzAuditSink, TracingAuthzAuditSink};
use crate::auth::engine::audit_sql::SqlAuthzAuditSink;
use crate::auth::engine::store::{EntityStore, StoreDelta, StoredEdge, StoredEntity, StoredPolicy};
use crate::seaorm::audit::history::AuditTables;
use kxed_core::audit::Actor;
use kxed_core::auth::{AuthzError, BoxFuture, EntityUid};
use sea_orm::DatabaseConnection;
use std::collections::HashMap;
use std::sync::Arc;

/// 基于 SeaORM 的权威 SQL `EntityStore`（支持 SQLite / PostgreSQL / MySQL）。
/// 全部 3 张表均包含标准 9 列审计字段（created/updated/deleted_at、by_id、by_type）。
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

impl EntityStore for SqlEntityStore {
    fn load_closure<'a>(
        &'a self,
        roots: &'a [EntityUid],
        now_us: i64,
    ) -> BoxFuture<'a, Result<Vec<StoredEntity>, AuthzError>> {
        Box::pin(self.load_closure_impl(roots, now_us))
    }

    fn upsert_entity<'a>(
        &'a self,
        entity: StoredEntity,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), AuthzError>> {
        Box::pin(async move {
            self.upsert_entity_impl(entity, actor, reason).await?;
            crate::auth::engine::closure_cache::invalidate();
            Ok(())
        })
    }

    fn delete_entity<'a>(
        &'a self,
        uid: &'a EntityUid,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), AuthzError>> {
        Box::pin(async move {
            self.delete_entity_impl(uid, actor, reason).await?;
            crate::auth::engine::closure_cache::invalidate();
            Ok(())
        })
    }

    fn grant_edge<'a>(
        &'a self,
        edge: StoredEdge,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), AuthzError>> {
        Box::pin(async move {
            self.grant_edge_impl(edge, actor, reason).await?;
            crate::auth::engine::closure_cache::invalidate();
            Ok(())
        })
    }

    fn revoke_edge<'a>(
        &'a self,
        child: &'a EntityUid,
        parent: &'a EntityUid,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), AuthzError>> {
        Box::pin(async move {
            self.revoke_edge_impl(child, parent, actor, reason).await?;
            crate::auth::engine::closure_cache::invalidate();
            Ok(())
        })
    }

    fn list_policies<'a>(&'a self) -> BoxFuture<'a, Result<Vec<StoredPolicy>, AuthzError>> {
        Box::pin(self.list_policies_impl())
    }

    fn put_policy<'a>(
        &'a self,
        policy: StoredPolicy,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<u64, AuthzError>> {
        Box::pin(async move {
            let rev = self.put_policy_impl(policy, actor, reason).await?;
            crate::auth::engine::closure_cache::invalidate();
            Ok(rev)
        })
    }

    fn current_revision<'a>(&'a self) -> BoxFuture<'a, Result<u64, AuthzError>> {
        Box::pin(async move {
            let backend = self.db.get_database_backend();
            self.current_revision_on(&self.db, backend).await
        })
    }

    fn authoritative_revision<'a>(&'a self) -> BoxFuture<'a, Result<u64, AuthzError>> {
        Box::pin(async move {
            let backend = self.db.get_database_backend();
            self.authoritative_revision_on(&self.db, backend).await
        })
    }

    fn authority_id<'a>(&'a self) -> BoxFuture<'a, Result<Option<String>, AuthzError>> {
        Box::pin(async move {
            let backend = self.db.get_database_backend();
            self.authority_id_on(&self.db, backend).await.map(Some)
        })
    }

    fn authoritative_state<'a>(
        &'a self,
    ) -> BoxFuture<'a, Result<(Option<String>, u64), AuthzError>> {
        Box::pin(async move {
            let backend = self.db.get_database_backend();
            self.authoritative_state_on(&self.db, backend).await
        })
    }

    fn list_entities_by_type<'a>(
        &'a self,
        entity_type: &'a str,
    ) -> BoxFuture<'a, Result<Vec<StoredEntity>, AuthzError>> {
        Box::pin(self.list_entities_by_type_impl(entity_type))
    }

    fn list_edges_by_child<'a>(
        &'a self,
        child: &'a EntityUid,
        now_us: i64,
    ) -> BoxFuture<'a, Result<Vec<StoredEdge>, AuthzError>> {
        Box::pin(self.list_edges_by_child_impl(child, now_us))
    }

    fn list_edges_by_parent<'a>(
        &'a self,
        parent: &'a EntityUid,
        now_us: i64,
    ) -> BoxFuture<'a, Result<Vec<StoredEdge>, AuthzError>> {
        Box::pin(self.list_edges_by_parent_impl(parent, now_us))
    }

    fn list_edges_by_children<'a>(
        &'a self,
        children: &'a [EntityUid],
        now_us: i64,
    ) -> BoxFuture<'a, Result<HashMap<EntityUid, Vec<StoredEdge>>, AuthzError>> {
        Box::pin(self.list_edges_by_children_impl(children, now_us))
    }

    fn list_entity_created_at_by_type<'a>(
        &'a self,
        entity_type: &'a str,
    ) -> BoxFuture<'a, Result<HashMap<String, i64>, AuthzError>> {
        Box::pin(self.list_entity_created_at_by_type_impl(entity_type))
    }

    fn paginate_entity_ids_by_created_at<'a>(
        &'a self,
        entity_type: &'a str,
        descending: bool,
        limit: u64,
        offset: u64,
    ) -> BoxFuture<'a, Result<(Vec<String>, u64), AuthzError>> {
        Box::pin(self.paginate_entity_ids_by_created_at_impl(
            entity_type,
            descending,
            limit,
            offset,
        ))
    }

    fn create_entity_unique<'a>(
        &'a self,
        entity: StoredEntity,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), AuthzError>> {
        Box::pin(async move {
            self.create_entity_unique_impl(entity, actor, reason)
                .await?;
            crate::auth::engine::closure_cache::invalidate();
            Ok(())
        })
    }

    fn upsert_entities_atomic<'a>(
        &'a self,
        entities: Vec<StoredEntity>,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), AuthzError>> {
        Box::pin(async move {
            self.upsert_entities_atomic_impl(entities, actor, reason)
                .await?;
            crate::auth::engine::closure_cache::invalidate();
            Ok(())
        })
    }

    fn export_delta<'a>(
        &'a self,
        since_revision: u64,
        now_us: i64,
    ) -> BoxFuture<'a, Result<StoreDelta, AuthzError>> {
        Box::pin(self.export_delta_impl(since_revision, now_us))
    }

    fn apply_delta<'a>(&'a self, delta: &'a StoreDelta) -> BoxFuture<'a, Result<(), AuthzError>> {
        Box::pin(async move {
            self.apply_delta_impl(delta).await?;
            crate::auth::engine::closure_cache::invalidate();
            Ok(())
        })
    }
}
