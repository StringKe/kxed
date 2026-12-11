use super::SqlEntityStore;
use crate::auth::engine::store::{EntityStatus, StoredEdge, StoredEntity};
use kxed_core::auth::{AttrValue, AuthzError, EntityUid};
use sea_orm::{ConnectionTrait, DbBackend, QueryResult, Statement, Value as SeaValue};
use std::collections::{BTreeMap, BTreeSet};

const AUTHZ_SYNC_STATE_KEY: &str = "hub";

impl SqlEntityStore {
    pub(crate) fn edges_table_ddl(
        backend: DbBackend,
        edges: &str,
        edges_child_idx: &str,
    ) -> String {
        let inline_index = if backend == DbBackend::MySql {
            format!(
                ",\n                    INDEX {edges_child_idx} (child_type, child_id, deleted_at)"
            )
        } else {
            String::new()
        };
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
                    PRIMARY KEY (child_type, child_id, parent_type, parent_id){inline_index}
                )"#
        )
    }

    async fn ensure_edges_child_index(
        &self,
        backend: DbBackend,
        edges: &str,
        edges_child_idx: &str,
    ) -> Result<(), AuthzError> {
        if backend == DbBackend::MySql {
            let exists_sql = "SELECT COUNT(*) AS cnt FROM information_schema.statistics \
                              WHERE table_schema = DATABASE() AND table_name = ? AND index_name = ?";
            let row = self
                .db
                .query_one_raw(Statement::from_sql_and_values(
                    backend,
                    exists_sql,
                    vec![
                        SeaValue::from(edges.to_owned()),
                        SeaValue::from(edges_child_idx.to_owned()),
                    ],
                ))
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!("check authz edges index failed: {err}"))
                })?;
            let count: i64 = row.and_then(|r| r.try_get("", "cnt").ok()).unwrap_or(0);
            if count > 0 {
                return Ok(());
            }
            let create_sql = format!(
                "CREATE INDEX {edges_child_idx} ON {edges} (child_type, child_id, deleted_at)"
            );
            if let Err(err) = self
                .db
                .execute_raw(Statement::from_string(backend, create_sql))
                .await
            {
                let msg = err.to_string();
                if msg.contains("Duplicate key name") || msg.contains("1061") {
                    return Ok(());
                }
                return Err(AuthzError::Unavailable(format!(
                    "failed to create authz edges index: {err}"
                )));
            }
            return Ok(());
        }

        let create_sql = format!(
            "CREATE INDEX IF NOT EXISTS {edges_child_idx} ON {edges} (child_type, child_id, deleted_at)"
        );
        self.db
            .execute_raw(Statement::from_string(backend, create_sql))
            .await
            .map_err(|err| {
                AuthzError::Unavailable(format!("failed to create authz edges index: {err}"))
            })?;
        Ok(())
    }

    /// 幂等建表（含 9 列审计字段、独立 `metadata_json` 列与单调递增 `revision` 列）。
    pub async fn ensure_schema(&self) -> Result<(), AuthzError> {
        let backend = self.db.get_database_backend();
        let entities = &self.tables.entities;
        let edges = &self.tables.edges;
        let edges_child_idx = self.tables.edges_child_index();
        let policies = &self.tables.policies;
        let sync_state = self.tables.sync_state_table();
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
            Self::edges_table_ddl(backend, edges, &edges_child_idx),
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
            format!(
                r#"CREATE TABLE IF NOT EXISTS {sync_state} (
                    state_key VARCHAR(64) NOT NULL PRIMARY KEY,
                    authoritative_revision BIGINT NOT NULL DEFAULT 0,
                    updated_at BIGINT NOT NULL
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
        self.ensure_edges_child_index(backend, edges, &edges_child_idx)
            .await?;
        Ok(())
    }

    pub(super) fn placeholder(backend: DbBackend, idx: usize) -> String {
        match backend {
            DbBackend::Postgres => format!("${idx}"),
            _ => "?".to_owned(),
        }
    }

    pub(super) async fn current_revision_on<C: ConnectionTrait>(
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

    pub(super) async fn authoritative_revision_on<C: ConnectionTrait>(
        &self,
        conn: &C,
        backend: DbBackend,
    ) -> Result<u64, AuthzError> {
        let sync_state = self.tables.sync_state_table();
        let p1 = Self::placeholder(backend, 1);
        let sql = format!(
            "SELECT authoritative_revision AS rev FROM {sync_state} WHERE state_key = {p1}"
        );
        let row = conn
            .query_one_raw(Statement::from_sql_and_values(
                backend,
                sql,
                vec![SeaValue::from(AUTHZ_SYNC_STATE_KEY.to_owned())],
            ))
            .await
            .map_err(|err| {
                AuthzError::Unavailable(format!("query authoritative_revision failed: {err}"))
            })?;
        let rev: i64 = row.and_then(|r| r.try_get("", "rev").ok()).unwrap_or(0);
        Ok(rev.max(0) as u64)
    }

    pub(super) async fn set_authoritative_revision_on<C: ConnectionTrait>(
        &self,
        conn: &C,
        backend: DbBackend,
        revision: u64,
        now_us: i64,
    ) -> Result<(), AuthzError> {
        let sync_state = self.tables.sync_state_table();
        let p1 = Self::placeholder(backend, 1);
        let del_sql = format!("DELETE FROM {sync_state} WHERE state_key = {p1}");
        conn.execute_raw(Statement::from_sql_and_values(
            backend,
            del_sql,
            vec![SeaValue::from(AUTHZ_SYNC_STATE_KEY.to_owned())],
        ))
        .await
        .map_err(|err| {
            AuthzError::Unavailable(format!("delete authoritative_revision failed: {err}"))
        })?;
        let p2 = Self::placeholder(backend, 2);
        let p3 = Self::placeholder(backend, 3);
        let ins_sql = format!(
            "INSERT INTO {sync_state} (state_key, authoritative_revision, updated_at) VALUES ({p1}, {p2}, {p3})"
        );
        conn.execute_raw(Statement::from_sql_and_values(
            backend,
            ins_sql,
            vec![
                SeaValue::from(AUTHZ_SYNC_STATE_KEY.to_owned()),
                SeaValue::from(revision as i64),
                SeaValue::from(now_us),
            ],
        ))
        .await
        .map_err(|err| {
            AuthzError::Unavailable(format!("upsert authoritative_revision failed: {err}"))
        })?;
        Ok(())
    }

    pub(super) fn parse_entity_row(row: &QueryResult) -> Result<StoredEntity, AuthzError> {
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

    pub(super) fn parse_edge_row(row: &QueryResult) -> Result<StoredEdge, AuthzError> {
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
