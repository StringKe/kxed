use super::SqlEntityStore;
use super::comments::{
    EDGES_CHILD_INDEX_COMMENT, EDGES_PARENT_INDEX_COMMENT, EDGES_REVISION_INDEX_COMMENT,
    ENTITIES_REVISION_INDEX_COMMENT, ENTITIES_TYPE_CREATED_INDEX_COMMENT,
    POLICIES_REVISION_INDEX_COMMENT,
};
use crate::auth::engine::store::{EntityStatus, StoredEntity};
use crate::seaorm::sql::comments::escape as escape_comment;
use kxed_core::auth::{AttrValue, AuthzError, EntityUid};
use sea_orm::{ConnectionTrait, DbBackend, QueryResult, Statement, Value as SeaValue};
use std::collections::{BTreeMap, BTreeSet};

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
                ",\n                    INDEX {edges_child_idx} (child_type, child_id, deleted_at) COMMENT '{}',\n                    INDEX {parent_idx} (parent_type, parent_id, deleted_at) COMMENT '{}',\n                    INDEX {rev_idx} (revision) COMMENT '{}'",
                escape_comment(EDGES_CHILD_INDEX_COMMENT),
                escape_comment(EDGES_PARENT_INDEX_COMMENT),
                escape_comment(EDGES_REVISION_INDEX_COMMENT),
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
        comment: &str,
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
            let create_sql = format!(
                "CREATE INDEX {index_name} ON {table} ({columns}) COMMENT '{}'",
                escape_comment(comment)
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
        let policies_rev_idx = self.tables.policies_revision_index();
        let policies = &self.tables.policies;
        let sync_state = self.tables.sync_state_table();
        let manifests = self.tables.manifests_table();
        let policy_templates = self.tables.policy_templates_table();
        let template_links = self.tables.template_links_table();
        let tpl_rev_idx = self.tables.policy_templates_revision_index();
        let link_rev_idx = self.tables.template_links_revision_index();
        let link_tpl_idx = self.tables.template_links_template_index();
        let ent_mysql_idx = if backend == DbBackend::MySql {
            format!(
                ",\n                    INDEX {entities_rev_idx} (revision) COMMENT '{}',\n                    INDEX {entities_created_idx} (entity_type, deleted_at, created_at, entity_id) COMMENT '{}'",
                escape_comment(ENTITIES_REVISION_INDEX_COMMENT),
                escape_comment(ENTITIES_TYPE_CREATED_INDEX_COMMENT),
            )
        } else {
            String::new()
        };
        let pol_mysql_idx = if backend == DbBackend::MySql {
            format!(
                ",\n                    INDEX {policies_rev_idx} (revision) COMMENT '{}'",
                escape_comment(POLICIES_REVISION_INDEX_COMMENT),
            )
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
                    authority_id VARCHAR(64) NULL,
                    updated_at BIGINT NOT NULL
                )"#
            ),
            Self::manifests_table_ddl(backend, &manifests),
            Self::policy_templates_table_ddl(backend, &policy_templates, &tpl_rev_idx),
            Self::template_links_table_ddl(backend, &template_links, &link_rev_idx, &link_tpl_idx),
        ];

        for sql in stmts {
            self.db
                .execute_raw(Statement::from_string(backend, sql))
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!("failed to create authz tables: {err}"))
                })?;
        }
        for (table, idx, cols, comment) in super::comments::all_indexes(&self.tables) {
            self.ensure_index(backend, &table, &idx, cols, comment)
                .await?;
        }
        self.ensure_sync_state_column(backend).await?;
        super::comments::ensure_comments(self).await?;
        Ok(())
    }

    pub(super) fn placeholder(backend: DbBackend, idx: usize) -> String {
        crate::seaorm::sql::placeholder(backend, idx)
    }

    pub(super) async fn current_revision_on<C: ConnectionTrait>(
        &self,
        conn: &C,
        backend: DbBackend,
    ) -> Result<u64, AuthzError> {
        let manifests = self.tables.manifests_table();
        let policy_templates = self.tables.policy_templates_table();
        let template_links = self.tables.template_links_table();
        let sql = format!(
            "SELECT COALESCE(MAX(rev), 0) AS rev FROM (\
             SELECT MAX(revision) AS rev FROM {} \
             UNION ALL SELECT MAX(revision) AS rev FROM {} \
             UNION ALL SELECT MAX(revision) AS rev FROM {} \
             UNION ALL SELECT MAX(revision) AS rev FROM {} \
             UNION ALL SELECT MAX(revision) AS rev FROM {} \
             UNION ALL SELECT MAX(revision) AS rev FROM {}\
             ) u",
            self.tables.entities,
            self.tables.edges,
            self.tables.policies,
            manifests,
            policy_templates,
            template_links,
        );
        let row = conn
            .query_one_raw(Statement::from_string(backend, sql))
            .await
            .map_err(|err| AuthzError::Unavailable(format!("query revision failed: {err}")))?;
        let rev: i64 = row.and_then(|r| r.try_get("", "rev").ok()).unwrap_or(0);
        Ok(rev.max(0) as u64)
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
