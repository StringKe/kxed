//! SQL `EntityStore` 后端（基于 SeaORM，全表接入标准 9 列审计字段）。

use crate::auth::engine::audit::{AuthzAuditSink, TracingAuthzAuditSink};
use crate::auth::engine::store::{
    now_utc_us, validate_edge_mutation, EntityStatus, EntityStore, StoredEdge, StoredEntity,
    StoredPolicy,
};
use kxed_core::audit::{Actor, AuthzChangeEvent, AuthzChangeKind};
use kxed_core::auth::{AttrValue, AuthzError, BoxFuture, EntityUid};
use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, Statement, Value as SeaValue};
use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::sync::Arc;

pub const AUTH_ENTITIES_TABLE: &str = "kxed_auth_entities";
pub const AUTH_EDGES_TABLE: &str = "kxed_auth_edges";
pub const AUTH_POLICIES_TABLE: &str = "kxed_auth_policies";

/// 基于 SeaORM 的权威 SQL `EntityStore`（支持 SQLite / PostgreSQL / MySQL）。
///
/// 全部 3 张表均包含标准 9 列审计字段：
/// `created_at`, `created_by_id`, `created_by_type`,
/// `updated_at`, `updated_by_id`, `updated_by_type`,
/// `deleted_at`, `deleted_by_id`, `deleted_by_type`。
pub struct SqlEntityStore {
    db: DatabaseConnection,
    audit: Arc<dyn AuthzAuditSink>,
}

impl SqlEntityStore {
    pub fn new(db: DatabaseConnection) -> Self {
        Self {
            db,
            audit: Arc::new(TracingAuthzAuditSink),
        }
    }

    pub fn with_audit_sink(mut self, audit: Arc<dyn AuthzAuditSink>) -> Self {
        self.audit = audit;
        self
    }

    /// 幂等建表（含 9 列审计字段与索引）。
    pub async fn ensure_schema(&self) -> Result<(), AuthzError> {
        let backend = self.db.get_database_backend();
        let stmts = [
            format!(
                r#"CREATE TABLE IF NOT EXISTS {AUTH_ENTITIES_TABLE} (
                    entity_type VARCHAR(128) NOT NULL,
                    entity_id VARCHAR(256) NOT NULL,
                    attrs_json TEXT NOT NULL,
                    status VARCHAR(32) NOT NULL DEFAULT 'active',
                    replaced_by_type VARCHAR(128) NULL,
                    replaced_by_id VARCHAR(256) NULL,
                    created_at BIGINT NOT NULL,
                    created_by_id VARCHAR(256) NULL,
                    created_by_type VARCHAR(64) NULL,
                    updated_at BIGINT NOT NULL,
                    updated_by_id VARCHAR(256) NULL,
                    updated_by_type VARCHAR(64) NULL,
                    deleted_at BIGINT NULL,
                    deleted_by_id VARCHAR(256) NULL,
                    deleted_by_type VARCHAR(64) NULL,
                    PRIMARY KEY (entity_type, entity_id)
                )"#
            ),
            format!(
                r#"CREATE TABLE IF NOT EXISTS {AUTH_EDGES_TABLE} (
                    child_type VARCHAR(128) NOT NULL,
                    child_id VARCHAR(256) NOT NULL,
                    parent_type VARCHAR(128) NOT NULL,
                    parent_id VARCHAR(256) NOT NULL,
                    expires_at_us BIGINT NULL,
                    granted_by_type VARCHAR(64) NOT NULL,
                    granted_by_id VARCHAR(256) NOT NULL,
                    reason TEXT NOT NULL,
                    created_at BIGINT NOT NULL,
                    created_by_id VARCHAR(256) NULL,
                    created_by_type VARCHAR(64) NULL,
                    updated_at BIGINT NOT NULL,
                    updated_by_id VARCHAR(256) NULL,
                    updated_by_type VARCHAR(64) NULL,
                    deleted_at BIGINT NULL,
                    deleted_by_id VARCHAR(256) NULL,
                    deleted_by_type VARCHAR(64) NULL,
                    PRIMARY KEY (child_type, child_id, parent_type, parent_id)
                )"#
            ),
            format!(
                r#"CREATE TABLE IF NOT EXISTS {AUTH_POLICIES_TABLE} (
                    policy_id VARCHAR(191) NOT NULL PRIMARY KEY,
                    source TEXT NOT NULL,
                    revision BIGINT NOT NULL,
                    enabled BOOLEAN NOT NULL DEFAULT TRUE,
                    created_at BIGINT NOT NULL,
                    created_by_id VARCHAR(256) NULL,
                    created_by_type VARCHAR(64) NULL,
                    updated_at BIGINT NOT NULL,
                    updated_by_id VARCHAR(256) NULL,
                    updated_by_type VARCHAR(64) NULL,
                    deleted_at BIGINT NULL,
                    deleted_by_id VARCHAR(256) NULL,
                    deleted_by_type VARCHAR(64) NULL
                )"#
            ),
        ];

        for sql in stmts {
            self.db
                .execute_raw(Statement::from_string(backend, sql))
                .await
                .map_err(|err| AuthzError::Unavailable(format!("failed to create authz tables: {err}")))?;
        }
        Ok(())
    }

    fn placeholder(backend: DbBackend, idx: usize) -> String {
        match backend {
            DbBackend::Postgres => format!("${idx}"),
            _ => "?".to_owned(),
        }
    }
}

impl EntityStore for SqlEntityStore {
    fn load_closure<'a>(
        &'a self,
        roots: &'a [EntityUid],
        now_us: i64,
    ) -> BoxFuture<'a, Result<Vec<StoredEntity>, AuthzError>> {
        Box::pin(async move {
            let backend = self.db.get_database_backend();
            let p1 = Self::placeholder(backend, 1);
            let p2 = Self::placeholder(backend, 2);
            let p3 = Self::placeholder(backend, 3);

            let mut visited: HashSet<EntityUid> = HashSet::new();
            let mut queue: VecDeque<EntityUid> = roots.iter().cloned().collect();
            let mut result = Vec::new();

            while let Some(uid) = queue.pop_front() {
                if !visited.insert(uid.clone()) {
                    continue;
                }
                let entity_sql = format!(
                    "SELECT attrs_json, status, replaced_by_type, replaced_by_id FROM {AUTH_ENTITIES_TABLE} WHERE entity_type = {p1} AND entity_id = {p2} AND deleted_at IS NULL"
                );
                let row = self
                    .db
                    .query_one_raw(Statement::from_sql_and_values(
                        backend,
                        entity_sql,
                        vec![
                            SeaValue::from(uid.entity_type().to_owned()),
                            SeaValue::from(uid.id().to_owned()),
                        ],
                    ))
                    .await
                    .map_err(|err| AuthzError::Unavailable(format!("load entity failed: {err}")))?;

                let mut attrs: BTreeMap<String, AttrValue> = BTreeMap::new();
                let mut status = EntityStatus::Active;
                if let Some(row) = row {
                    let attrs_json: String = row.try_get("", "attrs_json").unwrap_or_default();
                    if !attrs_json.is_empty() {
                        attrs = serde_json::from_str(&attrs_json).unwrap_or_default();
                    }
                    let status_str: String = row.try_get("", "status").unwrap_or_default();
                    if status_str == "deprecated" {
                        let r_ty: Option<String> = row.try_get("", "replaced_by_type").ok().flatten();
                        let r_id: Option<String> = row.try_get("", "replaced_by_id").ok().flatten();
                        let replaced_by = match (r_ty, r_id) {
                            (Some(t), Some(i)) => EntityUid::new(t, i).ok(),
                            _ => None,
                        };
                        status = EntityStatus::Deprecated { replaced_by };
                    }
                }

                let edge_sql = format!(
                    "SELECT parent_type, parent_id FROM {AUTH_EDGES_TABLE} WHERE child_type = {p1} AND child_id = {p2} AND deleted_at IS NULL AND (expires_at_us IS NULL OR expires_at_us > {p3})"
                );
                let edge_rows = self
                    .db
                    .query_all_raw(Statement::from_sql_and_values(
                        backend,
                        edge_sql,
                        vec![
                            SeaValue::from(uid.entity_type().to_owned()),
                            SeaValue::from(uid.id().to_owned()),
                            SeaValue::from(now_us),
                        ],
                    ))
                    .await
                    .map_err(|err| AuthzError::Unavailable(format!("load edges failed: {err}")))?;

                let mut parents = BTreeSet::new();
                for erow in edge_rows {
                    let p_ty: String = erow.try_get("", "parent_type").map_err(|e| {
                        AuthzError::Internal(format!("invalid edge parent_type column: {e}"))
                    })?;
                    let p_id: String = erow.try_get("", "parent_id").map_err(|e| {
                        AuthzError::Internal(format!("invalid edge parent_id column: {e}"))
                    })?;
                    let parent_uid = EntityUid::new(p_ty, p_id)?;
                    if !visited.contains(&parent_uid) {
                        queue.push_back(parent_uid.clone());
                    }
                    parents.insert(parent_uid);
                }

                result.push(StoredEntity {
                    uid,
                    attrs,
                    parents,
                    status,
                });
            }
            Ok(result)
        })
    }

    fn upsert_entity<'a>(
        &'a self,
        entity: StoredEntity,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), AuthzError>> {
        Box::pin(async move {
            if reason.trim().is_empty() {
                return Err(AuthzError::Internal(
                    "authorization change requires a non-empty reason".to_owned(),
                ));
            }
            let backend = self.db.get_database_backend();
            let now = now_utc_us();
            let attrs_json = serde_json::to_string(&entity.attrs)
                .map_err(|err| AuthzError::Internal(format!("serialize entity attrs: {err}")))?;
            let (status_str, rep_ty, rep_id) = match &entity.status {
                EntityStatus::Active => ("active", None::<String>, None::<String>),
                EntityStatus::Deprecated { replaced_by } => (
                    "deprecated",
                    replaced_by.as_ref().map(|u| u.entity_type().to_owned()),
                    replaced_by.as_ref().map(|u| u.id().to_owned()),
                ),
            };
            let actor_ty = actor.entity_type().to_owned();
            let actor_id = actor.entity_id().map(str::to_owned);

            let del_sql = format!(
                "DELETE FROM {AUTH_ENTITIES_TABLE} WHERE entity_type = {} AND entity_id = {}",
                Self::placeholder(backend, 1),
                Self::placeholder(backend, 2)
            );
            self.db
                .execute_raw(Statement::from_sql_and_values(
                    backend,
                    del_sql,
                    vec![
                        SeaValue::from(entity.uid.entity_type().to_owned()),
                        SeaValue::from(entity.uid.id().to_owned()),
                    ],
                ))
                .await
                .map_err(|err| AuthzError::Unavailable(format!("upsert entity delete step failed: {err}")))?;

            let placeholders: Vec<String> = (1..=12).map(|i| Self::placeholder(backend, i)).collect();
            let ins_sql = format!(
                "INSERT INTO {AUTH_ENTITIES_TABLE} (entity_type, entity_id, attrs_json, status, replaced_by_type, replaced_by_id, created_at, created_by_id, created_by_type, updated_at, updated_by_id, updated_by_type) VALUES ({})",
                placeholders.join(", ")
            );
            self.db
                .execute_raw(Statement::from_sql_and_values(
                    backend,
                    ins_sql,
                    vec![
                        SeaValue::from(entity.uid.entity_type().to_owned()),
                        SeaValue::from(entity.uid.id().to_owned()),
                        SeaValue::from(attrs_json),
                        SeaValue::from(status_str.to_owned()),
                        SeaValue::from(rep_ty),
                        SeaValue::from(rep_id),
                        SeaValue::from(now),
                        SeaValue::from(actor_id.clone()),
                        SeaValue::from(Some(actor_ty.clone())),
                        SeaValue::from(now),
                        SeaValue::from(actor_id),
                        SeaValue::from(Some(actor_ty)),
                    ],
                ))
                .await
                .map_err(|err| AuthzError::Unavailable(format!("upsert entity insert step failed: {err}")))?;

            if let Ok(mut event) = AuthzChangeEvent::new(
                AuthzChangeKind::EntityUpdated,
                actor,
                entity.uid.clone(),
                reason,
            ) {
                if let Ok(val) = serde_json::to_value(&entity) {
                    event = event.with_after(val);
                }
                self.audit.record_change(event);
            }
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
            if reason.trim().is_empty() {
                return Err(AuthzError::Internal(
                    "authorization change requires a non-empty reason".to_owned(),
                ));
            }
            let backend = self.db.get_database_backend();
            let now = now_utc_us();
            let actor_ty = actor.entity_type().to_owned();
            let actor_id = actor.entity_id().map(str::to_owned);

            let sql = format!(
                "UPDATE {AUTH_ENTITIES_TABLE} SET deleted_at = {}, deleted_by_id = {}, deleted_by_type = {} WHERE entity_type = {} AND entity_id = {} AND deleted_at IS NULL",
                Self::placeholder(backend, 1),
                Self::placeholder(backend, 2),
                Self::placeholder(backend, 3),
                Self::placeholder(backend, 4),
                Self::placeholder(backend, 5),
            );
            self.db
                .execute_raw(Statement::from_sql_and_values(
                    backend,
                    sql,
                    vec![
                        SeaValue::from(now),
                        SeaValue::from(actor_id),
                        SeaValue::from(Some(actor_ty)),
                        SeaValue::from(uid.entity_type().to_owned()),
                        SeaValue::from(uid.id().to_owned()),
                    ],
                ))
                .await
                .map_err(|err| AuthzError::Unavailable(format!("soft delete entity failed: {err}")))?;

            if let Ok(event) =
                AuthzChangeEvent::new(AuthzChangeKind::EntityDeleted, actor, uid.clone(), reason)
            {
                self.audit.record_change(event);
            }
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
            validate_edge_mutation(&edge.child, actor, reason)?;
            let backend = self.db.get_database_backend();
            let now = now_utc_us();
            let actor_ty = actor.entity_type().to_owned();
            let actor_id = actor.entity_id().map(str::to_owned);

            let del_sql = format!(
                "DELETE FROM {AUTH_EDGES_TABLE} WHERE child_type = {} AND child_id = {} AND parent_type = {} AND parent_id = {}",
                Self::placeholder(backend, 1),
                Self::placeholder(backend, 2),
                Self::placeholder(backend, 3),
                Self::placeholder(backend, 4),
            );
            self.db
                .execute_raw(Statement::from_sql_and_values(
                    backend,
                    del_sql,
                    vec![
                        SeaValue::from(edge.child.entity_type().to_owned()),
                        SeaValue::from(edge.child.id().to_owned()),
                        SeaValue::from(edge.parent.entity_type().to_owned()),
                        SeaValue::from(edge.parent.id().to_owned()),
                    ],
                ))
                .await
                .map_err(|err| AuthzError::Unavailable(format!("grant edge delete step failed: {err}")))?;

            let placeholders: Vec<String> = (1..=14).map(|i| Self::placeholder(backend, i)).collect();
            let ins_sql = format!(
                "INSERT INTO {AUTH_EDGES_TABLE} (child_type, child_id, parent_type, parent_id, expires_at_us, granted_by_type, granted_by_id, reason, created_at, created_by_id, created_by_type, updated_at, updated_by_id, updated_by_type) VALUES ({})",
                placeholders.join(", ")
            );
            self.db
                .execute_raw(Statement::from_sql_and_values(
                    backend,
                    ins_sql,
                    vec![
                        SeaValue::from(edge.child.entity_type().to_owned()),
                        SeaValue::from(edge.child.id().to_owned()),
                        SeaValue::from(edge.parent.entity_type().to_owned()),
                        SeaValue::from(edge.parent.id().to_owned()),
                        SeaValue::from(edge.expires_at_us),
                        SeaValue::from(edge.granted_by_type.clone()),
                        SeaValue::from(edge.granted_by_id.clone()),
                        SeaValue::from(edge.reason.clone()),
                        SeaValue::from(now),
                        SeaValue::from(actor_id.clone()),
                        SeaValue::from(Some(actor_ty.clone())),
                        SeaValue::from(now),
                        SeaValue::from(actor_id),
                        SeaValue::from(Some(actor_ty)),
                    ],
                ))
                .await
                .map_err(|err| AuthzError::Unavailable(format!("grant edge insert step failed: {err}")))?;

            if let Ok(mut event) =
                AuthzChangeEvent::new(AuthzChangeKind::EdgeGranted, actor, edge.child.clone(), reason)
            {
                if let Ok(val) = serde_json::to_value(&edge) {
                    event = event.with_after(val);
                }
                self.audit.record_change(event);
            }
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
            validate_edge_mutation(child, actor, reason)?;
            let backend = self.db.get_database_backend();
            let now = now_utc_us();
            let actor_ty = actor.entity_type().to_owned();
            let actor_id = actor.entity_id().map(str::to_owned);

            let sql = format!(
                "UPDATE {AUTH_EDGES_TABLE} SET deleted_at = {}, deleted_by_id = {}, deleted_by_type = {} WHERE child_type = {} AND child_id = {} AND parent_type = {} AND parent_id = {} AND deleted_at IS NULL",
                Self::placeholder(backend, 1),
                Self::placeholder(backend, 2),
                Self::placeholder(backend, 3),
                Self::placeholder(backend, 4),
                Self::placeholder(backend, 5),
                Self::placeholder(backend, 6),
                Self::placeholder(backend, 7),
            );
            self.db
                .execute_raw(Statement::from_sql_and_values(
                    backend,
                    sql,
                    vec![
                        SeaValue::from(now),
                        SeaValue::from(actor_id),
                        SeaValue::from(Some(actor_ty)),
                        SeaValue::from(child.entity_type().to_owned()),
                        SeaValue::from(child.id().to_owned()),
                        SeaValue::from(parent.entity_type().to_owned()),
                        SeaValue::from(parent.id().to_owned()),
                    ],
                ))
                .await
                .map_err(|err| AuthzError::Unavailable(format!("revoke edge failed: {err}")))?;

            if let Ok(event) =
                AuthzChangeEvent::new(AuthzChangeKind::EdgeRevoked, actor, child.clone(), reason)
            {
                self.audit.record_change(event);
            }
            Ok(())
        })
    }

    fn list_policies<'a>(&'a self) -> BoxFuture<'a, Result<Vec<StoredPolicy>, AuthzError>> {
        Box::pin(async move {
            let backend = self.db.get_database_backend();
            let sql = format!(
                "SELECT policy_id, source, revision, enabled FROM {AUTH_POLICIES_TABLE} WHERE deleted_at IS NULL AND enabled = TRUE ORDER BY policy_id ASC"
            );
            let rows = self
                .db
                .query_all_raw(Statement::from_string(backend, sql))
                .await
                .map_err(|err| AuthzError::Unavailable(format!("list policies failed: {err}")))?;

            let mut out = Vec::with_capacity(rows.len());
            for row in rows {
                let id: String = row.try_get("", "policy_id").unwrap_or_default();
                let source: String = row.try_get("", "source").unwrap_or_default();
                let revision: i64 = row.try_get("", "revision").unwrap_or(0);
                let enabled: bool = row.try_get("", "enabled").unwrap_or(true);
                out.push(StoredPolicy {
                    id,
                    source,
                    revision: revision.max(0) as u64,
                    enabled,
                });
            }
            Ok(out)
        })
    }

    fn put_policy<'a>(
        &'a self,
        policy: StoredPolicy,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<u64, AuthzError>> {
        Box::pin(async move {
            if reason.trim().is_empty() {
                return Err(AuthzError::Internal(
                    "authorization change requires a non-empty reason".to_owned(),
                ));
            }
            let rev = self.current_revision().await? + 1;
            let backend = self.db.get_database_backend();
            let now = now_utc_us();
            let actor_ty = actor.entity_type().to_owned();
            let actor_id = actor.entity_id().map(str::to_owned);

            let del_sql = format!(
                "DELETE FROM {AUTH_POLICIES_TABLE} WHERE policy_id = {}",
                Self::placeholder(backend, 1)
            );
            self.db
                .execute_raw(Statement::from_sql_and_values(
                    backend,
                    del_sql,
                    vec![SeaValue::from(policy.id.clone())],
                ))
                .await
                .map_err(|err| AuthzError::Unavailable(format!("put policy delete step failed: {err}")))?;

            let placeholders: Vec<String> = (1..=10).map(|i| Self::placeholder(backend, i)).collect();
            let ins_sql = format!(
                "INSERT INTO {AUTH_POLICIES_TABLE} (policy_id, source, revision, enabled, created_at, created_by_id, created_by_type, updated_at, updated_by_id, updated_by_type) VALUES ({})",
                placeholders.join(", ")
            );
            self.db
                .execute_raw(Statement::from_sql_and_values(
                    backend,
                    ins_sql,
                    vec![
                        SeaValue::from(policy.id.clone()),
                        SeaValue::from(policy.source.clone()),
                        SeaValue::from(rev as i64),
                        SeaValue::from(policy.enabled),
                        SeaValue::from(now),
                        SeaValue::from(actor_id.clone()),
                        SeaValue::from(Some(actor_ty.clone())),
                        SeaValue::from(now),
                        SeaValue::from(actor_id),
                        SeaValue::from(Some(actor_ty)),
                    ],
                ))
                .await
                .map_err(|err| AuthzError::Unavailable(format!("put policy insert step failed: {err}")))?;

            if let Ok(target) = EntityUid::new("Policy", policy.id.clone()) {
                if let Ok(event) =
                    AuthzChangeEvent::new(AuthzChangeKind::PolicyPublished, actor, target, reason)
                {
                    self.audit.record_change(event);
                }
            }
            Ok(rev)
        })
    }

    fn current_revision<'a>(&'a self) -> BoxFuture<'a, Result<u64, AuthzError>> {
        Box::pin(async move {
            let backend = self.db.get_database_backend();
            let sql = format!("SELECT COALESCE(MAX(revision), 0) AS rev FROM {AUTH_POLICIES_TABLE}");
            let row = self
                .db
                .query_one_raw(Statement::from_string(backend, sql))
                .await
                .map_err(|err| AuthzError::Unavailable(format!("query revision failed: {err}")))?;
            let rev: i64 = row
                .and_then(|r| r.try_get("", "rev").ok())
                .unwrap_or(0);
            Ok(rev.max(0) as u64)
        })
    }
}
