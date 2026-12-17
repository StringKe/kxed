use super::SqlEntityStore;
use crate::auth::engine::store::{StoreDelta, StoredEdge, StoredEntity};
use kxed_core::auth::{AuthzError, EntityUid};
use sea_orm::{ConnectionTrait, Statement, Value as SeaValue};

impl SqlEntityStore {
    pub(super) async fn list_entities_by_type_impl(
        &self,
        entity_type: &str,
    ) -> Result<Vec<StoredEntity>, AuthzError> {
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
    }

    pub(super) async fn list_edges_by_child_impl(
        &self,
        child: &EntityUid,
        now_us: i64,
    ) -> Result<Vec<StoredEdge>, AuthzError> {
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
            .map_err(|err| AuthzError::Unavailable(format!("list edges by child failed: {err}")))?;

        let mut out = Vec::with_capacity(rows.len());
        for row in &rows {
            out.push(Self::parse_edge_row(row)?);
        }
        Ok(out)
    }

    pub(super) async fn list_edges_by_parent_impl(
        &self,
        parent: &EntityUid,
        now_us: i64,
    ) -> Result<Vec<StoredEdge>, AuthzError> {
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
    }

    pub(super) async fn export_delta_impl(
        &self,
        since_revision: u64,
        now_us: i64,
    ) -> Result<StoreDelta, AuthzError> {
        let backend = self.db.get_database_backend();
        let entities_table = &self.tables.entities;
        let edges_table = &self.tables.edges;
        let policies_table = &self.tables.policies;
        let revision = self.current_revision_on(&self.db, backend).await?;
        let authority_id = Some(self.authority_id_on(&self.db, backend).await?);
        if since_revision == 0 && revision == 0 {
            return Ok(StoreDelta {
                authority_id,
                revision: 0,
                is_full: true,
                ..StoreDelta::default()
            });
        }
        if revision <= since_revision {
            return Ok(StoreDelta {
                authority_id,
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

            let policies = self.list_policies_impl().await?;
            let policy_templates = self.list_policy_templates_impl().await?;
            let template_links = self.list_template_links_impl(now_us).await?;
            return Ok(StoreDelta {
                authority_id,
                revision,
                is_full: true,
                entities,
                edges,
                policies,
                policy_templates,
                template_links,
                deleted_entities: Vec::new(),
                deleted_edges: Vec::new(),
                deleted_policy_templates: Vec::new(),
                deleted_template_links: Vec::new(),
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
            .map_err(|err| AuthzError::Unavailable(format!("export delta edges failed: {err}")))?;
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

        let policy_changed_sql =
            format!("SELECT COUNT(*) AS cnt FROM {policies_table} WHERE revision > {p1}");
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
            self.list_policies_impl().await?
        } else {
            Vec::new()
        };

        let (policy_templates, template_links, deleted_policy_templates, deleted_template_links) =
            self.export_templates_and_links_delta(since_revision, now_us)
                .await?;

        Ok(StoreDelta {
            authority_id,
            revision,
            is_full: false,
            entities,
            edges,
            policies,
            policy_templates,
            template_links,
            deleted_entities,
            deleted_edges,
            deleted_policy_templates,
            deleted_template_links,
        })
    }

    pub(super) fn parse_edge_row(row: &sea_orm::QueryResult) -> Result<StoredEdge, AuthzError> {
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
