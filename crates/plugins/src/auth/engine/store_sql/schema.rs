use super::SqlEntityStore;
use crate::auth::engine::store::{EntityStatus, StoredEntity};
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
            let max_parent = 63 - "_parent_deleted".len();
            let parent_idx = format!("{}_parent_deleted", &edges[..edges.len().min(max_parent)]);
            let max_rev = 63 - "_revision".len();
            let rev_idx = format!("{}_revision", &edges[..edges.len().min(max_rev)]);
            format!(
                ",\n                    INDEX {edges_child_idx} (child_type, child_id, deleted_at),\n                    INDEX {parent_idx} (parent_type, parent_id, deleted_at),\n                    INDEX {rev_idx} (revision)"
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

    async fn ensure_index(
        &self,
        backend: DbBackend,
        table: &str,
        index_name: &str,
        columns: &str,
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
                        SeaValue::from(table.to_owned()),
                        SeaValue::from(index_name.to_owned()),
                    ],
                ))
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!("check authz index {index_name} failed: {err}"))
                })?;
            let count: i64 = row.and_then(|r| r.try_get("", "cnt").ok()).unwrap_or(0);
            if count > 0 {
                return Ok(());
            }
            let create_sql = format!("CREATE INDEX {index_name} ON {table} ({columns})");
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
                    "failed to create authz index {index_name}: {err}"
                )));
            }
            return Ok(());
        }

        let create_sql = format!("CREATE INDEX IF NOT EXISTS {index_name} ON {table} ({columns})");
        self.db
            .execute_raw(Statement::from_string(backend, create_sql))
            .await
            .map_err(|err| {
                AuthzError::Unavailable(format!("failed to create authz index {index_name}: {err}"))
            })?;
        Ok(())
    }

    /// 幂等建表（含 9 列审计字段、独立 `metadata_json` 列与单调递增 `revision` 列）。
    pub async fn ensure_schema(&self) -> Result<(), AuthzError> {
        let backend = self.db.get_database_backend();
        let entities = &self.tables.entities;
        let edges = &self.tables.edges;
        let entities_rev_idx = self.tables.entities_revision_index();
        let entities_created_idx = self.tables.entities_type_created_index();
        let edges_child_idx = self.tables.edges_child_index();
        let edges_parent_idx = self.tables.edges_parent_index();
        let edges_rev_idx = self.tables.edges_revision_index();
        let policies_rev_idx = self.tables.policies_revision_index();
        let policies = &self.tables.policies;
        let sync_state = self.tables.sync_state_table();
        let ent_mysql_idx = if backend == DbBackend::MySql {
            format!(
                ",\n                    INDEX {entities_rev_idx} (revision),\n                    INDEX {entities_created_idx} (entity_type, deleted_at, created_at, entity_id)"
            )
        } else {
            String::new()
        };
        let pol_mysql_idx = if backend == DbBackend::MySql {
            format!(",\n                    INDEX {policies_rev_idx} (revision)")
        } else {
            String::new()
        };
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
                    PRIMARY KEY (entity_type, entity_id){ent_mysql_idx}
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
                    deleted_by_type VARCHAR(64) NULL{pol_mysql_idx}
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
        for (table, idx, cols) in [
            (entities.as_str(), entities_rev_idx.as_str(), "revision"),
            (
                entities.as_str(),
                entities_created_idx.as_str(),
                "entity_type, deleted_at, created_at, entity_id",
            ),
            (
                edges.as_str(),
                edges_child_idx.as_str(),
                "child_type, child_id, deleted_at",
            ),
            (
                edges.as_str(),
                edges_parent_idx.as_str(),
                "parent_type, parent_id, deleted_at",
            ),
            (edges.as_str(), edges_rev_idx.as_str(), "revision"),
            (policies.as_str(), policies_rev_idx.as_str(), "revision"),
        ] {
            self.ensure_index(backend, table, idx, cols).await?;
        }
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
}
