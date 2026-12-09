//! SQL `EntityStore` 后端（基于 SeaORM，全表接入标准 9 列审计字段与独立 `metadata_json` 列）。

use crate::auth::engine::audit::{AuthzAuditSink, TracingAuthzAuditSink};
use crate::auth::engine::audit_sql::SqlAuthzAuditSink;
use crate::auth::engine::store::{
    now_utc_us, validate_edge_mutation, EntityStatus, EntityStore, StoreDelta, StoredEdge,
    StoredEntity, StoredPolicy,
};
use kxed_core::audit::{Actor, AuthzChangeEvent, AuthzChangeKind};
use kxed_core::auth::{AttrValue, AuthzError, BoxFuture, EntityUid};
use sea_orm::{
    ConnectionTrait, DatabaseConnection, DbBackend, QueryResult, Statement, TransactionTrait,
    Value as SeaValue,
};
use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::sync::Arc;

pub const AUTH_ENTITIES_TABLE: &str = "kxed_auth_entities";
pub const AUTH_EDGES_TABLE: &str = "kxed_auth_edges";
pub const AUTH_POLICIES_TABLE: &str = "kxed_auth_policies";

const MAX_SQL_IDENTIFIER_LEN: usize = 63;

/// [`AuthzTables`] 校验错误。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AuthzTablesError {
    #[error("authz table prefix must not be empty")]
    EmptyPrefix,
    #[error("invalid SQL table identifier for `{field}`: {value:?} (must match ^[a-zA-Z_][a-zA-Z0-9_]{{0,62}}$)")]
    InvalidIdentifier { field: &'static str, value: String },
    #[error("duplicate authz table name: {name:?} (entities, edges and policies must be distinct)")]
    DuplicateTableName { name: String },
}

fn is_valid_sql_identifier(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > MAX_SQL_IDENTIFIER_LEN {
        return false;
    }
    let first = bytes[0];
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return false;
    }
    bytes[1..]
        .iter()
        .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
}

/// `SqlEntityStore` 使用的 3 张表名配置；默认使用 `kxed_auth_entities` / `kxed_auth_edges` / `kxed_auth_policies`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthzTables {
    pub entities: String,
    pub edges: String,
    pub policies: String,
}

impl Default for AuthzTables {
    fn default() -> Self {
        Self {
            entities: AUTH_ENTITIES_TABLE.to_owned(),
            edges: AUTH_EDGES_TABLE.to_owned(),
            policies: AUTH_POLICIES_TABLE.to_owned(),
        }
    }
}

impl AuthzTables {
    /// 显式指定 3 张表名；严格校验每张表名符合 `^[a-zA-Z_][a-zA-Z0-9_]{0,62}$` 且互不重复。
    pub fn new(
        entities: impl Into<String>,
        edges: impl Into<String>,
        policies: impl Into<String>,
    ) -> Result<Self, AuthzTablesError> {
        let tables = Self {
            entities: entities.into(),
            edges: edges.into(),
            policies: policies.into(),
        };
        tables.validate()?;
        Ok(tables)
    }

    /// 按统一前缀生成 3 张表名（如 `"app"` 或 `"app_"` -> `app_auth_entities` / `app_auth_edges` / `app_auth_policies`）。
    pub fn with_prefix(prefix: &str) -> Result<Self, AuthzTablesError> {
        if prefix.is_empty() {
            return Err(AuthzTablesError::EmptyPrefix);
        }
        let sep = if prefix.ends_with('_') { "" } else { "_" };
        Self::new(
            format!("{prefix}{sep}auth_entities"),
            format!("{prefix}{sep}auth_edges"),
            format!("{prefix}{sep}auth_policies"),
        )
    }

    /// 校验当前配置中的 3 张表名均合法且互不重复。
    pub fn validate(&self) -> Result<(), AuthzTablesError> {
        let entries = [
            ("entities", &self.entities),
            ("edges", &self.edges),
            ("policies", &self.policies),
        ];
        let mut seen = HashSet::with_capacity(entries.len());
        for (field, value) in entries {
            if !is_valid_sql_identifier(value) {
                return Err(AuthzTablesError::InvalidIdentifier {
                    field,
                    value: value.clone(),
                });
            }
            if !seen.insert(value.as_str()) {
                return Err(AuthzTablesError::DuplicateTableName {
                    name: value.clone(),
                });
            }
        }
        Ok(())
    }
}

/// 基于 SeaORM 的权威 SQL `EntityStore`（支持 SQLite / PostgreSQL / MySQL）。
///
/// 全部 3 张表均包含标准 9 列审计字段：
/// `created_at`, `created_by_id`, `created_by_type`,
/// `updated_at`, `updated_by_id`, `updated_by_type`,
/// `deleted_at`, `deleted_by_id`, `deleted_by_type`。
pub struct SqlEntityStore {
    db: DatabaseConnection,
    tables: AuthzTables,
    audit: Arc<dyn AuthzAuditSink>,
    transactional_audit: bool,
}

impl SqlEntityStore {
    pub fn new(db: DatabaseConnection) -> Self {
        Self {
            db,
            tables: AuthzTables::default(),
            audit: Arc::new(TracingAuthzAuditSink),
            transactional_audit: false,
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
            transactional_audit: false,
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
    /// 写入 `kxed_audit_log`，事务回滚时审计记录同步回滚。
    pub fn with_sql_audit_sink(mut self, sink: Arc<SqlAuthzAuditSink>) -> Self {
        self.audit = sink;
        self.transactional_audit = true;
        self
    }

    /// 返回底层 SeaORM 连接句柄。
    pub fn db(&self) -> &DatabaseConnection {
        &self.db
    }

    /// 幂等建表（含 9 列审计字段、独立 `metadata_json` 列与单调递增 `revision` 列）。
    pub async fn ensure_schema(&self) -> Result<(), AuthzError> {
        let backend = self.db.get_database_backend();
        let entities = &self.tables.entities;
        let edges = &self.tables.edges;
        let policies = &self.tables.policies;
        let stmts = [
            format!(
                r#"CREATE TABLE IF NOT EXISTS {entities} (
                    entity_type VARCHAR(128) NOT NULL,
                    entity_id VARCHAR(256) NOT NULL,
                    attrs_json TEXT NOT NULL,
                    metadata_json TEXT NOT NULL,
                    status VARCHAR(32) NOT NULL DEFAULT 'active',
                    replaced_by_type VARCHAR(128) NULL,
                    replaced_by_id VARCHAR(256) NULL,
                    revision BIGINT NOT NULL DEFAULT 0,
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
                r#"CREATE TABLE IF NOT EXISTS {edges} (
                    child_type VARCHAR(128) NOT NULL,
                    child_id VARCHAR(256) NOT NULL,
                    parent_type VARCHAR(128) NOT NULL,
                    parent_id VARCHAR(256) NOT NULL,
                    expires_at_us BIGINT NULL,
                    granted_by_type VARCHAR(64) NOT NULL,
                    granted_by_id VARCHAR(256) NOT NULL,
                    reason TEXT NOT NULL,
                    revision BIGINT NOT NULL DEFAULT 0,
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
                r#"CREATE TABLE IF NOT EXISTS {policies} (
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
                .map_err(|err| {
                    AuthzError::Unavailable(format!("failed to create authz tables: {err}"))
                })?;
        }
        Ok(())
    }

    fn placeholder(backend: DbBackend, idx: usize) -> String {
        match backend {
            DbBackend::Postgres => format!("${idx}"),
            _ => "?".to_owned(),
        }
    }

    async fn current_revision_on<C: ConnectionTrait>(
        &self,
        conn: &C,
        backend: DbBackend,
    ) -> Result<u64, AuthzError> {
        let mut max_rev: i64 = 0;
        for table in [
            self.tables.entities.as_str(),
            self.tables.edges.as_str(),
            self.tables.policies.as_str(),
        ] {
            let sql = format!("SELECT COALESCE(MAX(revision), 0) AS rev FROM {table}");
            let row = conn
                .query_one_raw(Statement::from_string(backend, sql))
                .await
                .map_err(|err| AuthzError::Unavailable(format!("query revision failed: {err}")))?;
            let rev: i64 = row.and_then(|r| r.try_get("", "rev").ok()).unwrap_or(0);
            if rev > max_rev {
                max_rev = rev;
            }
        }
        Ok(max_rev.max(0) as u64)
    }

    fn parse_entity_row(row: &QueryResult) -> Result<StoredEntity, AuthzError> {
        let entity_type: String = row
            .try_get("", "entity_type")
            .map_err(|e| AuthzError::Internal(format!("invalid entity_type column: {e}")))?;
        let entity_id: String = row
            .try_get("", "entity_id")
            .map_err(|e| AuthzError::Internal(format!("invalid entity_id column: {e}")))?;
        let uid = EntityUid::new(entity_type, entity_id)?;
        let attrs_json: String = row.try_get("", "attrs_json").unwrap_or_default();
        let attrs: BTreeMap<String, AttrValue> = if attrs_json.is_empty() {
            BTreeMap::new()
        } else {
            serde_json::from_str(&attrs_json).unwrap_or_default()
        };
        let metadata_str: String = row.try_get("", "metadata_json").unwrap_or_default();
        let metadata_json = if metadata_str.is_empty() {
            "{}".to_owned()
        } else {
            metadata_str
        };
        let status_str: String = row.try_get("", "status").unwrap_or_default();
        let status = if status_str == "deprecated" {
            let r_ty: Option<String> = row.try_get("", "replaced_by_type").ok().flatten();
            let r_id: Option<String> = row.try_get("", "replaced_by_id").ok().flatten();
            let replaced_by = match (r_ty, r_id) {
                (Some(t), Some(i)) => EntityUid::new(t, i).ok(),
                _ => None,
            };
            EntityStatus::Deprecated { replaced_by }
        } else {
            EntityStatus::Active
        };
        Ok(StoredEntity {
            uid,
            attrs,
            metadata_json,
            parents: BTreeSet::new(),
            status,
        })
    }

    fn parse_edge_row(row: &QueryResult) -> Result<StoredEdge, AuthzError> {
        let c_ty: String = row
            .try_get("", "child_type")
            .map_err(|e| AuthzError::Internal(format!("invalid edge child_type column: {e}")))?;
        let c_id: String = row
            .try_get("", "child_id")
            .map_err(|e| AuthzError::Internal(format!("invalid edge child_id column: {e}")))?;
        let p_ty: String = row
            .try_get("", "parent_type")
            .map_err(|e| AuthzError::Internal(format!("invalid edge parent_type column: {e}")))?;
        let p_id: String = row
            .try_get("", "parent_id")
            .map_err(|e| AuthzError::Internal(format!("invalid edge parent_id column: {e}")))?;
        let expires_at_us: Option<i64> = row.try_get("", "expires_at_us").ok().flatten();
        let granted_by_type: String = row.try_get("", "granted_by_type").unwrap_or_default();
        let granted_by_id: String = row.try_get("", "granted_by_id").unwrap_or_default();
        let reason: String = row.try_get("", "reason").unwrap_or_default();
        Ok(StoredEdge {
            child: EntityUid::new(c_ty, c_id)?,
            parent: EntityUid::new(p_ty, p_id)?,
            expires_at_us,
            granted_by_type,
            granted_by_id,
            reason,
        })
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
            let entities = &self.tables.entities;
            let edges = &self.tables.edges;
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
                    "SELECT entity_type, entity_id, attrs_json, metadata_json, status, replaced_by_type, replaced_by_id \
                     FROM {entities} WHERE entity_type = {p1} AND entity_id = {p2} AND deleted_at IS NULL"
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

                let mut entity = match row {
                    Some(row) => Self::parse_entity_row(&row)?,
                    None => StoredEntity::new(uid.clone()),
                };

                let edge_sql = format!(
                    "SELECT parent_type, parent_id FROM {edges} WHERE child_type = {p1} AND child_id = {p2} AND deleted_at IS NULL AND (expires_at_us IS NULL OR expires_at_us > {p3})"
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
                    entity.parents.insert(parent_uid);
                }

                result.push(entity);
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
            let metadata_json = if entity.metadata_json.trim().is_empty() {
                "{}".to_owned()
            } else {
                entity.metadata_json.clone()
            };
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

            let tx = self.db.begin().await.map_err(|err| {
                AuthzError::Unavailable(format!("begin upsert_entity tx failed: {err}"))
            })?;
            let rev = self.current_revision_on(&tx, backend).await? + 1;
            let entities = &self.tables.entities;

            let del_sql = format!(
                "DELETE FROM {entities} WHERE entity_type = {} AND entity_id = {}",
                Self::placeholder(backend, 1),
                Self::placeholder(backend, 2)
            );
            tx.execute_raw(Statement::from_sql_and_values(
                backend,
                del_sql,
                vec![
                    SeaValue::from(entity.uid.entity_type().to_owned()),
                    SeaValue::from(entity.uid.id().to_owned()),
                ],
            ))
            .await
            .map_err(|err| {
                AuthzError::Unavailable(format!("upsert entity delete step failed: {err}"))
            })?;

            let placeholders: Vec<String> = (1..=14).map(|i| Self::placeholder(backend, i)).collect();
            let ins_sql = format!(
                "INSERT INTO {entities} (entity_type, entity_id, attrs_json, metadata_json, status, replaced_by_type, replaced_by_id, revision, created_at, created_by_id, created_by_type, updated_at, updated_by_id, updated_by_type) VALUES ({})",
                placeholders.join(", ")
            );
            tx.execute_raw(Statement::from_sql_and_values(
                backend,
                ins_sql,
                vec![
                    SeaValue::from(entity.uid.entity_type().to_owned()),
                    SeaValue::from(entity.uid.id().to_owned()),
                    SeaValue::from(attrs_json),
                    SeaValue::from(metadata_json),
                    SeaValue::from(status_str.to_owned()),
                    SeaValue::from(rep_ty),
                    SeaValue::from(rep_id),
                    SeaValue::from(rev as i64),
                    SeaValue::from(now),
                    SeaValue::from(actor_id.clone()),
                    SeaValue::from(Some(actor_ty.clone())),
                    SeaValue::from(now),
                    SeaValue::from(actor_id),
                    SeaValue::from(Some(actor_ty)),
                ],
            ))
            .await
            .map_err(|err| {
                AuthzError::Unavailable(format!("upsert entity insert step failed: {err}"))
            })?;

            let change_event = AuthzChangeEvent::new(
                AuthzChangeKind::EntityUpdated,
                actor,
                entity.uid.clone(),
                reason,
            )
            .ok()
            .map(|mut event| {
                if let Ok(val) = serde_json::to_value(&entity) {
                    event = event.with_after(val);
                }
                event
            });

            if self.transactional_audit {
                if let Some(ref event) = change_event {
                    SqlAuthzAuditSink::record_change_on(&tx, event).await?;
                }
            }

            tx.commit().await.map_err(|err| {
                AuthzError::Unavailable(format!("commit upsert_entity tx failed: {err}"))
            })?;

            if !self.transactional_audit {
                if let Some(event) = change_event {
                    self.audit.record_change(event);
                }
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

            let tx = self.db.begin().await.map_err(|err| {
                AuthzError::Unavailable(format!("begin delete_entity tx failed: {err}"))
            })?;
            let rev = self.current_revision_on(&tx, backend).await? + 1;
            let entities = &self.tables.entities;
            let edges = &self.tables.edges;

            let sql = format!(
                "UPDATE {entities} SET deleted_at = {}, deleted_by_id = {}, deleted_by_type = {}, updated_at = {}, revision = {} WHERE entity_type = {} AND entity_id = {} AND deleted_at IS NULL",
                Self::placeholder(backend, 1),
                Self::placeholder(backend, 2),
                Self::placeholder(backend, 3),
                Self::placeholder(backend, 4),
                Self::placeholder(backend, 5),
                Self::placeholder(backend, 6),
                Self::placeholder(backend, 7),
            );
            tx.execute_raw(Statement::from_sql_and_values(
                backend,
                sql,
                vec![
                    SeaValue::from(now),
                    SeaValue::from(actor_id.clone()),
                    SeaValue::from(Some(actor_ty.clone())),
                    SeaValue::from(now),
                    SeaValue::from(rev as i64),
                    SeaValue::from(uid.entity_type().to_owned()),
                    SeaValue::from(uid.id().to_owned()),
                ],
            ))
            .await
            .map_err(|err| {
                AuthzError::Unavailable(format!("soft delete entity failed: {err}"))
            })?;

            let edge_sql = format!(
                "UPDATE {edges} SET deleted_at = {}, deleted_by_id = {}, deleted_by_type = {}, updated_at = {}, revision = {} \
                 WHERE ((child_type = {} AND child_id = {}) OR (parent_type = {} AND parent_id = {})) AND deleted_at IS NULL",
                Self::placeholder(backend, 1),
                Self::placeholder(backend, 2),
                Self::placeholder(backend, 3),
                Self::placeholder(backend, 4),
                Self::placeholder(backend, 5),
                Self::placeholder(backend, 6),
                Self::placeholder(backend, 7),
                Self::placeholder(backend, 8),
                Self::placeholder(backend, 9),
            );
            tx.execute_raw(Statement::from_sql_and_values(
                backend,
                edge_sql,
                vec![
                    SeaValue::from(now),
                    SeaValue::from(actor_id),
                    SeaValue::from(Some(actor_ty)),
                    SeaValue::from(now),
                    SeaValue::from(rev as i64),
                    SeaValue::from(uid.entity_type().to_owned()),
                    SeaValue::from(uid.id().to_owned()),
                    SeaValue::from(uid.entity_type().to_owned()),
                    SeaValue::from(uid.id().to_owned()),
                ],
            ))
            .await
            .map_err(|err| {
                AuthzError::Unavailable(format!("soft delete entity edges failed: {err}"))
            })?;

            let change_event =
                AuthzChangeEvent::new(AuthzChangeKind::EntityDeleted, actor, uid.clone(), reason)
                    .ok();
            if self.transactional_audit {
                if let Some(ref event) = change_event {
                    SqlAuthzAuditSink::record_change_on(&tx, event).await?;
                }
            }

            tx.commit().await.map_err(|err| {
                AuthzError::Unavailable(format!("commit delete_entity tx failed: {err}"))
            })?;

            if !self.transactional_audit {
                if let Some(event) = change_event {
                    self.audit.record_change(event);
                }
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

            let tx = self.db.begin().await.map_err(|err| {
                AuthzError::Unavailable(format!("begin grant_edge tx failed: {err}"))
            })?;
            let rev = self.current_revision_on(&tx, backend).await? + 1;
            let edges = &self.tables.edges;

            let del_sql = format!(
                "DELETE FROM {edges} WHERE child_type = {} AND child_id = {} AND parent_type = {} AND parent_id = {}",
                Self::placeholder(backend, 1),
                Self::placeholder(backend, 2),
                Self::placeholder(backend, 3),
                Self::placeholder(backend, 4),
            );
            tx.execute_raw(Statement::from_sql_and_values(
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
            .map_err(|err| {
                AuthzError::Unavailable(format!("grant edge delete step failed: {err}"))
            })?;

            let placeholders: Vec<String> = (1..=15).map(|i| Self::placeholder(backend, i)).collect();
            let ins_sql = format!(
                "INSERT INTO {edges} (child_type, child_id, parent_type, parent_id, expires_at_us, granted_by_type, granted_by_id, reason, revision, created_at, created_by_id, created_by_type, updated_at, updated_by_id, updated_by_type) VALUES ({})",
                placeholders.join(", ")
            );
            tx.execute_raw(Statement::from_sql_and_values(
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
                    SeaValue::from(rev as i64),
                    SeaValue::from(now),
                    SeaValue::from(actor_id.clone()),
                    SeaValue::from(Some(actor_ty.clone())),
                    SeaValue::from(now),
                    SeaValue::from(actor_id),
                    SeaValue::from(Some(actor_ty)),
                ],
            ))
            .await
            .map_err(|err| {
                AuthzError::Unavailable(format!("grant edge insert step failed: {err}"))
            })?;

            let change_event =
                AuthzChangeEvent::new(AuthzChangeKind::EdgeGranted, actor, edge.child.clone(), reason)
                    .ok()
                    .map(|mut event| {
                        if let Ok(val) = serde_json::to_value(&edge) {
                            event = event.with_after(val);
                        }
                        event
                    });
            if self.transactional_audit {
                if let Some(ref event) = change_event {
                    SqlAuthzAuditSink::record_change_on(&tx, event).await?;
                }
            }

            tx.commit().await.map_err(|err| {
                AuthzError::Unavailable(format!("commit grant_edge tx failed: {err}"))
            })?;

            if !self.transactional_audit {
                if let Some(event) = change_event {
                    self.audit.record_change(event);
                }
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

            let tx = self.db.begin().await.map_err(|err| {
                AuthzError::Unavailable(format!("begin revoke_edge tx failed: {err}"))
            })?;
            let rev = self.current_revision_on(&tx, backend).await? + 1;
            let edges = &self.tables.edges;

            let sql = format!(
                "UPDATE {edges} SET deleted_at = {}, deleted_by_id = {}, deleted_by_type = {}, updated_at = {}, revision = {} WHERE child_type = {} AND child_id = {} AND parent_type = {} AND parent_id = {} AND deleted_at IS NULL",
                Self::placeholder(backend, 1),
                Self::placeholder(backend, 2),
                Self::placeholder(backend, 3),
                Self::placeholder(backend, 4),
                Self::placeholder(backend, 5),
                Self::placeholder(backend, 6),
                Self::placeholder(backend, 7),
                Self::placeholder(backend, 8),
                Self::placeholder(backend, 9),
            );
            tx.execute_raw(Statement::from_sql_and_values(
                backend,
                sql,
                vec![
                    SeaValue::from(now),
                    SeaValue::from(actor_id),
                    SeaValue::from(Some(actor_ty)),
                    SeaValue::from(now),
                    SeaValue::from(rev as i64),
                    SeaValue::from(child.entity_type().to_owned()),
                    SeaValue::from(child.id().to_owned()),
                    SeaValue::from(parent.entity_type().to_owned()),
                    SeaValue::from(parent.id().to_owned()),
                ],
            ))
            .await
            .map_err(|err| AuthzError::Unavailable(format!("revoke edge failed: {err}")))?;

            let change_event =
                AuthzChangeEvent::new(AuthzChangeKind::EdgeRevoked, actor, child.clone(), reason)
                    .ok();
            if self.transactional_audit {
                if let Some(ref event) = change_event {
                    SqlAuthzAuditSink::record_change_on(&tx, event).await?;
                }
            }

            tx.commit().await.map_err(|err| {
                AuthzError::Unavailable(format!("commit revoke_edge tx failed: {err}"))
            })?;

            if !self.transactional_audit {
                if let Some(event) = change_event {
                    self.audit.record_change(event);
                }
            }
            Ok(())
        })
    }

    fn list_policies<'a>(&'a self) -> BoxFuture<'a, Result<Vec<StoredPolicy>, AuthzError>> {
        Box::pin(async move {
            let backend = self.db.get_database_backend();
            let policies = &self.tables.policies;
            let sql = format!(
                "SELECT policy_id, source, revision, enabled FROM {policies} WHERE deleted_at IS NULL AND enabled = TRUE ORDER BY policy_id ASC"
            );
            let rows = self
                .db
                .query_all_raw(Statement::from_string(backend, sql))
                .await
                .map_err(|err| AuthzError::Unavailable(format!("list policies failed: {err}")))?;

            let mut out = Vec::with_capacity(rows.len());
            for row in rows {
                let id: String = row.try_get("", "policy_id").map_err(|err| {
                    AuthzError::Unavailable(format!("decode auth_policies.policy_id failed: {err}"))
                })?;
                let source: String = row.try_get("", "source").map_err(|err| {
                    AuthzError::Unavailable(format!("decode auth_policies.source failed: {err}"))
                })?;
                let revision: i64 = row.try_get("", "revision").map_err(|err| {
                    AuthzError::Unavailable(format!("decode auth_policies.revision failed: {err}"))
                })?;
                let enabled: bool = row.try_get("", "enabled").map_err(|err| {
                    AuthzError::Unavailable(format!("decode auth_policies.enabled failed: {err}"))
                })?;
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
            let backend = self.db.get_database_backend();
            let now = now_utc_us();
            let actor_ty = actor.entity_type().to_owned();
            let actor_id = actor.entity_id().map(str::to_owned);

            let tx = self.db.begin().await.map_err(|err| {
                AuthzError::Unavailable(format!("begin put_policy tx failed: {err}"))
            })?;
            let rev = self.current_revision_on(&tx, backend).await? + 1;
            let policies = &self.tables.policies;

            let del_sql = format!(
                "DELETE FROM {policies} WHERE policy_id = {}",
                Self::placeholder(backend, 1)
            );
            tx.execute_raw(Statement::from_sql_and_values(
                backend,
                del_sql,
                vec![SeaValue::from(policy.id.clone())],
            ))
            .await
            .map_err(|err| {
                AuthzError::Unavailable(format!("put policy delete step failed: {err}"))
            })?;

            let placeholders: Vec<String> = (1..=10).map(|i| Self::placeholder(backend, i)).collect();
            let ins_sql = format!(
                "INSERT INTO {policies} (policy_id, source, revision, enabled, created_at, created_by_id, created_by_type, updated_at, updated_by_id, updated_by_type) VALUES ({})",
                placeholders.join(", ")
            );
            tx.execute_raw(Statement::from_sql_and_values(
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
            .map_err(|err| {
                AuthzError::Unavailable(format!("put policy insert step failed: {err}"))
            })?;

            let change_event = EntityUid::new("Policy", policy.id.clone()).ok().and_then(|target| {
                AuthzChangeEvent::new(AuthzChangeKind::PolicyPublished, actor, target, reason).ok()
            });
            if self.transactional_audit {
                if let Some(ref event) = change_event {
                    SqlAuthzAuditSink::record_change_on(&tx, event).await?;
                }
            }

            tx.commit().await.map_err(|err| {
                AuthzError::Unavailable(format!("commit put_policy tx failed: {err}"))
            })?;

            if !self.transactional_audit {
                if let Some(event) = change_event {
                    self.audit.record_change(event);
                }
            }
            Ok(rev)
        })
    }

    fn current_revision<'a>(&'a self) -> BoxFuture<'a, Result<u64, AuthzError>> {
        Box::pin(async move {
            let backend = self.db.get_database_backend();
            self.current_revision_on(&self.db, backend).await
        })
    }

    fn list_entities_by_type<'a>(
        &'a self,
        entity_type: &'a str,
    ) -> BoxFuture<'a, Result<Vec<StoredEntity>, AuthzError>> {
        Box::pin(async move {
            let backend = self.db.get_database_backend();
            let entities = &self.tables.entities;
            let p1 = Self::placeholder(backend, 1);
            let sql = format!(
                "SELECT entity_type, entity_id, attrs_json, metadata_json, status, replaced_by_type, replaced_by_id \
                 FROM {entities} \
                 WHERE entity_type = {p1} AND deleted_at IS NULL \
                 ORDER BY entity_id ASC"
            );
            let rows = self
                .db
                .query_all_raw(Statement::from_sql_and_values(
                    backend,
                    sql,
                    vec![SeaValue::from(entity_type.to_owned())],
                ))
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!("list entities by type failed: {err}"))
                })?;

            let mut out = Vec::with_capacity(rows.len());
            for row in &rows {
                out.push(Self::parse_entity_row(row)?);
            }
            Ok(out)
        })
    }

    fn list_edges_by_child<'a>(
        &'a self,
        child: &'a EntityUid,
        now_us: i64,
    ) -> BoxFuture<'a, Result<Vec<StoredEdge>, AuthzError>> {
        Box::pin(async move {
            let backend = self.db.get_database_backend();
            let edges = &self.tables.edges;
            let p1 = Self::placeholder(backend, 1);
            let p2 = Self::placeholder(backend, 2);
            let p3 = Self::placeholder(backend, 3);
            let sql = format!(
                "SELECT child_type, child_id, parent_type, parent_id, expires_at_us, granted_by_type, granted_by_id, reason \
                 FROM {edges} \
                 WHERE child_type = {p1} AND child_id = {p2} AND deleted_at IS NULL AND (expires_at_us IS NULL OR expires_at_us > {p3}) \
                 ORDER BY parent_type ASC, parent_id ASC"
            );
            let rows = self
                .db
                .query_all_raw(Statement::from_sql_and_values(
                    backend,
                    sql,
                    vec![
                        SeaValue::from(child.entity_type().to_owned()),
                        SeaValue::from(child.id().to_owned()),
                        SeaValue::from(now_us),
                    ],
                ))
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!("list edges by child failed: {err}"))
                })?;

            let mut out = Vec::with_capacity(rows.len());
            for row in &rows {
                out.push(Self::parse_edge_row(row)?);
            }
            Ok(out)
        })
    }

    fn list_edges_by_parent<'a>(
        &'a self,
        parent: &'a EntityUid,
        now_us: i64,
    ) -> BoxFuture<'a, Result<Vec<StoredEdge>, AuthzError>> {
        Box::pin(async move {
            let backend = self.db.get_database_backend();
            let edges = &self.tables.edges;
            let p1 = Self::placeholder(backend, 1);
            let p2 = Self::placeholder(backend, 2);
            let p3 = Self::placeholder(backend, 3);
            let sql = format!(
                "SELECT child_type, child_id, parent_type, parent_id, expires_at_us, granted_by_type, granted_by_id, reason \
                 FROM {edges} \
                 WHERE parent_type = {p1} AND parent_id = {p2} AND deleted_at IS NULL AND (expires_at_us IS NULL OR expires_at_us > {p3}) \
                 ORDER BY child_type ASC, child_id ASC"
            );
            let rows = self
                .db
                .query_all_raw(Statement::from_sql_and_values(
                    backend,
                    sql,
                    vec![
                        SeaValue::from(parent.entity_type().to_owned()),
                        SeaValue::from(parent.id().to_owned()),
                        SeaValue::from(now_us),
                    ],
                ))
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!("list edges by parent failed: {err}"))
                })?;

            let mut out = Vec::with_capacity(rows.len());
            for row in &rows {
                out.push(Self::parse_edge_row(row)?);
            }
            Ok(out)
        })
    }

    fn export_delta<'a>(
        &'a self,
        since_revision: u64,
        now_us: i64,
    ) -> BoxFuture<'a, Result<StoreDelta, AuthzError>> {
        Box::pin(async move {
            let backend = self.db.get_database_backend();
            let entities_table = &self.tables.entities;
            let edges_table = &self.tables.edges;
            let policies_table = &self.tables.policies;
            let revision = self.current_revision_on(&self.db, backend).await?;
            if revision <= since_revision {
                return Ok(StoreDelta {
                    revision,
                    ..StoreDelta::default()
                });
            }

            if since_revision == 0 {
                let ent_sql = format!(
                    "SELECT entity_type, entity_id, attrs_json, metadata_json, status, replaced_by_type, replaced_by_id \
                     FROM {entities_table} WHERE deleted_at IS NULL ORDER BY entity_type ASC, entity_id ASC"
                );
                let ent_rows = self
                    .db
                    .query_all_raw(Statement::from_string(backend, ent_sql))
                    .await
                    .map_err(|err| {
                        AuthzError::Unavailable(format!("export full entities failed: {err}"))
                    })?;
                let mut entities = Vec::with_capacity(ent_rows.len());
                for row in &ent_rows {
                    entities.push(Self::parse_entity_row(row)?);
                }

                let p1 = Self::placeholder(backend, 1);
                let edge_sql = format!(
                    "SELECT child_type, child_id, parent_type, parent_id, expires_at_us, granted_by_type, granted_by_id, reason \
                     FROM {edges_table} WHERE deleted_at IS NULL AND (expires_at_us IS NULL OR expires_at_us > {p1}) \
                     ORDER BY child_type ASC, child_id ASC, parent_type ASC, parent_id ASC"
                );
                let edge_rows = self
                    .db
                    .query_all_raw(Statement::from_sql_and_values(
                        backend,
                        edge_sql,
                        vec![SeaValue::from(now_us)],
                    ))
                    .await
                    .map_err(|err| {
                        AuthzError::Unavailable(format!("export full edges failed: {err}"))
                    })?;
                let mut edges = Vec::with_capacity(edge_rows.len());
                for row in &edge_rows {
                    edges.push(Self::parse_edge_row(row)?);
                }

                let policies = self.list_policies().await?;
                return Ok(StoreDelta {
                    revision,
                    is_full: true,
                    entities,
                    edges,
                    policies,
                    deleted_entities: Vec::new(),
                    deleted_edges: Vec::new(),
                });
            }

            let p1 = Self::placeholder(backend, 1);
            let p2 = Self::placeholder(backend, 2);

            let ent_sql = format!(
                "SELECT entity_type, entity_id, attrs_json, metadata_json, status, replaced_by_type, replaced_by_id, deleted_at \
                 FROM {entities_table} WHERE revision > {p1} ORDER BY entity_type ASC, entity_id ASC"
            );
            let ent_rows = self
                .db
                .query_all_raw(Statement::from_sql_and_values(
                    backend,
                    ent_sql,
                    vec![SeaValue::from(since_revision as i64)],
                ))
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!("export delta entities failed: {err}"))
                })?;
            let mut entities = Vec::new();
            let mut deleted_entities = Vec::new();
            for row in &ent_rows {
                let deleted_at: Option<i64> = row.try_get("", "deleted_at").ok().flatten();
                if deleted_at.is_some() {
                    let ty: String = row.try_get("", "entity_type").unwrap_or_default();
                    let id: String = row.try_get("", "entity_id").unwrap_or_default();
                    deleted_entities.push(EntityUid::new(ty, id)?);
                } else {
                    entities.push(Self::parse_entity_row(row)?);
                }
            }

            let edge_sql = format!(
                "SELECT child_type, child_id, parent_type, parent_id, expires_at_us, granted_by_type, granted_by_id, reason, deleted_at \
                 FROM {edges_table} WHERE revision > {p1} AND (deleted_at IS NOT NULL OR expires_at_us IS NULL OR expires_at_us > {p2}) \
                 ORDER BY child_type ASC, child_id ASC, parent_type ASC, parent_id ASC"
            );
            let edge_rows = self
                .db
                .query_all_raw(Statement::from_sql_and_values(
                    backend,
                    edge_sql,
                    vec![
                        SeaValue::from(since_revision as i64),
                        SeaValue::from(now_us),
                    ],
                ))
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!("export delta edges failed: {err}"))
                })?;
            let mut edges = Vec::new();
            let mut deleted_edges = Vec::new();
            for row in &edge_rows {
                let deleted_at: Option<i64> = row.try_get("", "deleted_at").ok().flatten();
                if deleted_at.is_some() {
                    let c_ty: String = row.try_get("", "child_type").unwrap_or_default();
                    let c_id: String = row.try_get("", "child_id").unwrap_or_default();
                    let p_ty: String = row.try_get("", "parent_type").unwrap_or_default();
                    let p_id: String = row.try_get("", "parent_id").unwrap_or_default();
                    deleted_edges.push((EntityUid::new(c_ty, c_id)?, EntityUid::new(p_ty, p_id)?));
                } else {
                    edges.push(Self::parse_edge_row(row)?);
                }
            }

            let policy_changed_sql = format!(
                "SELECT COUNT(*) AS cnt FROM {policies_table} WHERE revision > {p1}"
            );
            let p_row = self
                .db
                .query_one_raw(Statement::from_sql_and_values(
                    backend,
                    policy_changed_sql,
                    vec![SeaValue::from(since_revision as i64)],
                ))
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!("check delta policies failed: {err}"))
                })?;
            let policy_changed: i64 = p_row.and_then(|r| r.try_get("", "cnt").ok()).unwrap_or(0);
            let policies = if policy_changed > 0 {
                self.list_policies().await?
            } else {
                Vec::new()
            };

            Ok(StoreDelta {
                revision,
                is_full: false,
                entities,
                edges,
                policies,
                deleted_entities,
                deleted_edges,
            })
        })
    }

    fn apply_delta<'a>(
        &'a self,
        delta: &'a StoreDelta,
    ) -> BoxFuture<'a, Result<(), AuthzError>> {
        Box::pin(async move {
            let backend = self.db.get_database_backend();
            let entities_table = &self.tables.entities;
            let edges_table = &self.tables.edges;
            let policies_table = &self.tables.policies;
            let tx = self.db.begin().await.map_err(|err| {
                AuthzError::Unavailable(format!("begin apply_delta tx failed: {err}"))
            })?;
            let current = self.current_revision_on(&tx, backend).await?;
            if delta.revision <= current {
                tx.commit().await.map_err(|err| {
                    AuthzError::Unavailable(format!("commit noop apply_delta tx failed: {err}"))
                })?;
                return Ok(());
            }

            let now = now_utc_us();
            let rev = delta.revision as i64;

            if delta.is_full {
                tx.execute_raw(Statement::from_string(
                    backend,
                    format!("DELETE FROM {entities_table}"),
                ))
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!("apply_delta clear entities failed: {err}"))
                })?;
                tx.execute_raw(Statement::from_string(
                    backend,
                    format!("DELETE FROM {edges_table}"),
                ))
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!("apply_delta clear edges failed: {err}"))
                })?;
                if !delta.policies.is_empty() {
                    tx.execute_raw(Statement::from_string(
                        backend,
                        format!("DELETE FROM {policies_table}"),
                    ))
                    .await
                    .map_err(|err| {
                        AuthzError::Unavailable(format!("apply_delta clear policies failed: {err}"))
                    })?;
                }
            } else {
                let del_ent_sql = format!(
                    "UPDATE {entities_table} SET deleted_at = {}, deleted_by_type = {}, updated_at = {}, revision = {} \
                     WHERE entity_type = {} AND entity_id = {}",
                    Self::placeholder(backend, 1),
                    Self::placeholder(backend, 2),
                    Self::placeholder(backend, 3),
                    Self::placeholder(backend, 4),
                    Self::placeholder(backend, 5),
                    Self::placeholder(backend, 6),
                );
                for uid in &delta.deleted_entities {
                    tx.execute_raw(Statement::from_sql_and_values(
                        backend,
                        del_ent_sql.clone(),
                        vec![
                            SeaValue::from(now),
                            SeaValue::from(Some("sync".to_owned())),
                            SeaValue::from(now),
                            SeaValue::from(rev),
                            SeaValue::from(uid.entity_type().to_owned()),
                            SeaValue::from(uid.id().to_owned()),
                        ],
                    ))
                    .await
                    .map_err(|err| {
                        AuthzError::Unavailable(format!(
                            "apply_delta delete entity failed: {err}"
                        ))
                    })?;
                }
                let del_edge_sql = format!(
                    "UPDATE {edges_table} SET deleted_at = {}, deleted_by_type = {}, updated_at = {}, revision = {} \
                     WHERE child_type = {} AND child_id = {} AND parent_type = {} AND parent_id = {}",
                    Self::placeholder(backend, 1),
                    Self::placeholder(backend, 2),
                    Self::placeholder(backend, 3),
                    Self::placeholder(backend, 4),
                    Self::placeholder(backend, 5),
                    Self::placeholder(backend, 6),
                    Self::placeholder(backend, 7),
                    Self::placeholder(backend, 8),
                );
                for (child, parent) in &delta.deleted_edges {
                    tx.execute_raw(Statement::from_sql_and_values(
                        backend,
                        del_edge_sql.clone(),
                        vec![
                            SeaValue::from(now),
                            SeaValue::from(Some("sync".to_owned())),
                            SeaValue::from(now),
                            SeaValue::from(rev),
                            SeaValue::from(child.entity_type().to_owned()),
                            SeaValue::from(child.id().to_owned()),
                            SeaValue::from(parent.entity_type().to_owned()),
                            SeaValue::from(parent.id().to_owned()),
                        ],
                    ))
                    .await
                    .map_err(|err| {
                        AuthzError::Unavailable(format!("apply_delta delete edge failed: {err}"))
                    })?;
                }
            }

            let del_ent_pk = format!(
                "DELETE FROM {entities_table} WHERE entity_type = {} AND entity_id = {}",
                Self::placeholder(backend, 1),
                Self::placeholder(backend, 2),
            );
            let ent_ph: Vec<String> = (1..=14).map(|i| Self::placeholder(backend, i)).collect();
            let ins_ent_sql = format!(
                "INSERT INTO {entities_table} (entity_type, entity_id, attrs_json, metadata_json, status, replaced_by_type, replaced_by_id, revision, created_at, created_by_id, created_by_type, updated_at, updated_by_id, updated_by_type) VALUES ({})",
                ent_ph.join(", ")
            );
            for entity in &delta.entities {
                let attrs_json = serde_json::to_string(&entity.attrs).map_err(|err| {
                    AuthzError::Internal(format!("serialize entity attrs: {err}"))
                })?;
                let metadata_json = if entity.metadata_json.trim().is_empty() {
                    "{}".to_owned()
                } else {
                    entity.metadata_json.clone()
                };
                let (status_str, rep_ty, rep_id) = match &entity.status {
                    EntityStatus::Active => ("active", None::<String>, None::<String>),
                    EntityStatus::Deprecated { replaced_by } => (
                        "deprecated",
                        replaced_by.as_ref().map(|u| u.entity_type().to_owned()),
                        replaced_by.as_ref().map(|u| u.id().to_owned()),
                    ),
                };
                tx.execute_raw(Statement::from_sql_and_values(
                    backend,
                    del_ent_pk.clone(),
                    vec![
                        SeaValue::from(entity.uid.entity_type().to_owned()),
                        SeaValue::from(entity.uid.id().to_owned()),
                    ],
                ))
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!("apply_delta del entity failed: {err}"))
                })?;
                tx.execute_raw(Statement::from_sql_and_values(
                    backend,
                    ins_ent_sql.clone(),
                    vec![
                        SeaValue::from(entity.uid.entity_type().to_owned()),
                        SeaValue::from(entity.uid.id().to_owned()),
                        SeaValue::from(attrs_json),
                        SeaValue::from(metadata_json),
                        SeaValue::from(status_str.to_owned()),
                        SeaValue::from(rep_ty),
                        SeaValue::from(rep_id),
                        SeaValue::from(rev),
                        SeaValue::from(now),
                        SeaValue::from(Some("sync".to_owned())),
                        SeaValue::from(Some("system".to_owned())),
                        SeaValue::from(now),
                        SeaValue::from(Some("sync".to_owned())),
                        SeaValue::from(Some("system".to_owned())),
                    ],
                ))
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!("apply_delta ins entity failed: {err}"))
                })?;
            }

            let del_edge_pk = format!(
                "DELETE FROM {edges_table} WHERE child_type = {} AND child_id = {} AND parent_type = {} AND parent_id = {}",
                Self::placeholder(backend, 1),
                Self::placeholder(backend, 2),
                Self::placeholder(backend, 3),
                Self::placeholder(backend, 4),
            );
            let edge_ph: Vec<String> = (1..=15).map(|i| Self::placeholder(backend, i)).collect();
            let ins_edge_sql = format!(
                "INSERT INTO {edges_table} (child_type, child_id, parent_type, parent_id, expires_at_us, granted_by_type, granted_by_id, reason, revision, created_at, created_by_id, created_by_type, updated_at, updated_by_id, updated_by_type) VALUES ({})",
                edge_ph.join(", ")
            );
            for edge in &delta.edges {
                tx.execute_raw(Statement::from_sql_and_values(
                    backend,
                    del_edge_pk.clone(),
                    vec![
                        SeaValue::from(edge.child.entity_type().to_owned()),
                        SeaValue::from(edge.child.id().to_owned()),
                        SeaValue::from(edge.parent.entity_type().to_owned()),
                        SeaValue::from(edge.parent.id().to_owned()),
                    ],
                ))
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!("apply_delta del edge failed: {err}"))
                })?;
                tx.execute_raw(Statement::from_sql_and_values(
                    backend,
                    ins_edge_sql.clone(),
                    vec![
                        SeaValue::from(edge.child.entity_type().to_owned()),
                        SeaValue::from(edge.child.id().to_owned()),
                        SeaValue::from(edge.parent.entity_type().to_owned()),
                        SeaValue::from(edge.parent.id().to_owned()),
                        SeaValue::from(edge.expires_at_us),
                        SeaValue::from(edge.granted_by_type.clone()),
                        SeaValue::from(edge.granted_by_id.clone()),
                        SeaValue::from(edge.reason.clone()),
                        SeaValue::from(rev),
                        SeaValue::from(now),
                        SeaValue::from(Some("sync".to_owned())),
                        SeaValue::from(Some("system".to_owned())),
                        SeaValue::from(now),
                        SeaValue::from(Some("sync".to_owned())),
                        SeaValue::from(Some("system".to_owned())),
                    ],
                ))
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!("apply_delta ins edge failed: {err}"))
                })?;
            }

            if !delta.policies.is_empty() {
                tx.execute_raw(Statement::from_string(
                    backend,
                    format!("DELETE FROM {policies_table}"),
                ))
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!("apply_delta clear policies failed: {err}"))
                })?;
                let pol_ph: Vec<String> = (1..=10).map(|i| Self::placeholder(backend, i)).collect();
                let ins_pol_sql = format!(
                    "INSERT INTO {policies_table} (policy_id, source, revision, enabled, created_at, created_by_id, created_by_type, updated_at, updated_by_id, updated_by_type) VALUES ({})",
                    pol_ph.join(", ")
                );
                for policy in &delta.policies {
                    tx.execute_raw(Statement::from_sql_and_values(
                        backend,
                        ins_pol_sql.clone(),
                        vec![
                            SeaValue::from(policy.id.clone()),
                            SeaValue::from(policy.source.clone()),
                            SeaValue::from(rev),
                            SeaValue::from(policy.enabled),
                            SeaValue::from(now),
                            SeaValue::from(Some("sync".to_owned())),
                            SeaValue::from(Some("system".to_owned())),
                            SeaValue::from(now),
                            SeaValue::from(Some("sync".to_owned())),
                            SeaValue::from(Some("system".to_owned())),
                        ],
                    ))
                    .await
                    .map_err(|err| {
                        AuthzError::Unavailable(format!("apply_delta ins policy failed: {err}"))
                    })?;
                }
            }

            tx.commit().await.map_err(|err| {
                AuthzError::Unavailable(format!("commit apply_delta tx failed: {err}"))
            })?;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AuthzTables, AuthzTablesError, EntityStore, SqlEntityStore, StoredEdge, StoredEntity,
        StoredPolicy, AUTH_POLICIES_TABLE,
    };
    use kxed_core::audit::Actor;
    use kxed_core::auth::{AuthzError, EntityUid};
    use sea_orm::{ConnectionTrait, Database, DatabaseBackend, Statement};

    #[test]
    fn authz_tables_validation_and_prefix() {
        let def = AuthzTables::default();
        assert_eq!(def.entities, "kxed_auth_entities");
        assert_eq!(def.edges, "kxed_auth_edges");
        assert_eq!(def.policies, "kxed_auth_policies");
        assert!(def.validate().is_ok());

        let a = AuthzTables::with_prefix("app").unwrap();
        let b = AuthzTables::with_prefix("app_").unwrap();
        assert_eq!(a, b);
        assert_eq!(a.entities, "app_auth_entities");
        assert_eq!(a.edges, "app_auth_edges");
        assert_eq!(a.policies, "app_auth_policies");

        assert_eq!(
            AuthzTables::with_prefix(""),
            Err(AuthzTablesError::EmptyPrefix)
        );
        assert!(matches!(
            AuthzTables::with_prefix("9bad"),
            Err(AuthzTablesError::InvalidIdentifier { .. })
        ));
        assert!(matches!(
            AuthzTables::new("same", "same", "other"),
            Err(AuthzTablesError::DuplicateTableName { name }) if name == "same"
        ));
    }

    #[tokio::test]
    async fn custom_prefix_authz_tables_full_lifecycle() {
        let db = Database::connect("sqlite::memory:").await.unwrap();
        let tables = AuthzTables::with_prefix("crm").unwrap();
        let store = SqlEntityStore::new_with_tables(db.clone(), tables.clone()).unwrap();
        store.ensure_schema().await.unwrap();

        let actor = Actor::system();
        let user = EntityUid::new("User", "u1").unwrap();
        let role = EntityUid::new("Role", "admin").unwrap();
        store
            .upsert_entity(StoredEntity::new(user.clone()), &actor, "seed user")
            .await
            .unwrap();
        store
            .upsert_entity(StoredEntity::new(role.clone()), &actor, "seed role")
            .await
            .unwrap();
        store
            .grant_edge(
                StoredEdge {
                    child: user.clone(),
                    parent: role.clone(),
                    expires_at_us: None,
                    granted_by_type: "system".to_owned(),
                    granted_by_id: "0".to_owned(),
                    reason: "grant admin".to_owned(),
                },
                &actor,
                "grant admin",
            )
            .await
            .unwrap();
        store
            .put_policy(
                StoredPolicy {
                    id: "p1".to_owned(),
                    source: "permit(principal, action, resource);".to_owned(),
                    revision: 0,
                    enabled: true,
                },
                &actor,
                "publish policy",
            )
            .await
            .unwrap();

        let closure = store
            .load_closure(std::slice::from_ref(&user), 0)
            .await
            .unwrap();
        assert_eq!(closure.len(), 2);
        assert_eq!(store.list_policies().await.unwrap().len(), 1);
        let delta = store.export_delta(0, 0).await.unwrap();
        assert!(delta.is_full);
        assert_eq!(delta.entities.len(), 2);
        assert_eq!(delta.edges.len(), 1);
        assert_eq!(delta.policies.len(), 1);

        let mirror_db = Database::connect("sqlite::memory:").await.unwrap();
        let mirror_tables = AuthzTables::with_prefix("crm_mirror").unwrap();
        let mirror = SqlEntityStore::new_with_tables(mirror_db, mirror_tables).unwrap();
        mirror.ensure_schema().await.unwrap();
        mirror.apply_delta(&delta).await.unwrap();
        assert_eq!(mirror.list_policies().await.unwrap().len(), 1);

        store
            .revoke_edge(&user, &role, &actor, "revoke")
            .await
            .unwrap();
        store.delete_entity(&user, &actor, "delete").await.unwrap();

        let rows = db
            .query_all_raw(Statement::from_string(
                DatabaseBackend::Sqlite,
                "SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name",
            ))
            .await
            .unwrap();
        let names: Vec<String> = rows
            .into_iter()
            .map(|r| r.try_get("", "name").unwrap())
            .collect();
        assert!(names.contains(&tables.entities), "{names:?}");
        assert!(names.contains(&tables.edges), "{names:?}");
        assert!(names.contains(&tables.policies), "{names:?}");
        assert!(!names.iter().any(|n| n.starts_with("kxed_auth_")), "{names:?}");
    }

    #[tokio::test]
    async fn list_policies_propagates_column_decode_error() {
        let db = Database::connect("sqlite::memory:").await.unwrap();
        db.execute_raw(Statement::from_string(
            DatabaseBackend::Sqlite,
            format!(
                "CREATE TABLE {AUTH_POLICIES_TABLE} (\
                 policy_id TEXT, source TEXT, revision INTEGER, enabled BOOLEAN, deleted_at INTEGER)"
            ),
        ))
        .await
        .unwrap();
        db.execute_raw(Statement::from_string(
            DatabaseBackend::Sqlite,
            format!(
                "INSERT INTO {AUTH_POLICIES_TABLE} (policy_id, source, revision, enabled, deleted_at) \
                 VALUES ('p1', NULL, 1, 1, NULL)"
            ),
        ))
        .await
        .unwrap();

        let store = SqlEntityStore::new(db);
        let err = store
            .list_policies()
            .await
            .expect_err("NULL source column must propagate decode error instead of returning empty policy");
        assert!(matches!(err, AuthzError::Unavailable(_)), "{err:?}");
    }
}
