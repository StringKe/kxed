use super::delta_sql::{
    build_edge_pk_conds, build_uid_conds, dedup_last, row_placeholders, soft_delete_header,
    DELTA_DELETE_CHUNK, DELTA_EDGE_CHUNK, DELTA_ENTITY_CHUNK, DELTA_POLICY_CHUNK,
};
use super::SqlEntityStore;
use crate::auth::engine::store::{
    now_utc_us, EntityStatus, StoreDelta, StoredEdge, StoredEntity, StoredPolicy,
};
use kxed_core::auth::{AuthzError, EntityUid};
use sea_orm::{ConnectionTrait, DbBackend, Statement, TransactionTrait, Value as SeaValue};

impl SqlEntityStore {
    async fn apply_soft_deletes<C: ConnectionTrait>(
        &self,
        tx: &C,
        backend: DbBackend,
        delta: &StoreDelta,
        now: i64,
        rev: i64,
    ) -> Result<(), AuthzError> {
        let entities_table = &self.tables.entities;
        let edges_table = &self.tables.edges;
        let del_uids: Vec<&EntityUid> = delta.deleted_entities.iter().collect();
        for chunk in del_uids.chunks(DELTA_DELETE_CHUNK) {
            for (table, ty_col, id_col, extra_where, label) in [
                (
                    entities_table.as_str(),
                    "entity_type",
                    "entity_id",
                    "",
                    "delete entity",
                ),
                (
                    edges_table.as_str(),
                    "child_type",
                    "child_id",
                    "deleted_at IS NULL AND ",
                    "cascade delete entity edges",
                ),
                (
                    edges_table.as_str(),
                    "parent_type",
                    "parent_id",
                    "deleted_at IS NULL AND ",
                    "cascade delete entity edges",
                ),
            ] {
                let mut idx = 1;
                let (set_clause, mut vals) = soft_delete_header(backend, now, rev, &mut idx);
                let cond = build_uid_conds(backend, chunk, ty_col, id_col, &mut idx, &mut vals);
                let sql = format!("UPDATE {table} {set_clause} WHERE {extra_where}({cond})");
                tx.execute_raw(Statement::from_sql_and_values(backend, sql, vals))
                    .await
                    .map_err(|err| {
                        AuthzError::Unavailable(format!("apply_delta {label} failed: {err}"))
                    })?;
            }
        }

        let del_edges: Vec<(&EntityUid, &EntityUid)> =
            delta.deleted_edges.iter().map(|(c, p)| (c, p)).collect();
        for chunk in del_edges.chunks(DELTA_DELETE_CHUNK) {
            let mut idx = 1;
            let (set_clause, mut vals) = soft_delete_header(backend, now, rev, &mut idx);
            let cond = build_edge_pk_conds(backend, chunk, &mut idx, &mut vals);
            let sql = format!("UPDATE {edges_table} {set_clause} WHERE {cond}");
            tx.execute_raw(Statement::from_sql_and_values(backend, sql, vals))
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!("apply_delta delete edge failed: {err}"))
                })?;
        }
        Ok(())
    }

    async fn apply_entities_batch<C: ConnectionTrait>(
        &self,
        tx: &C,
        backend: DbBackend,
        entities: &[StoredEntity],
        is_full: bool,
        now: i64,
        rev: i64,
    ) -> Result<(), AuthzError> {
        let table = &self.tables.entities;
        let deduped = dedup_last(entities, |e| &e.uid);
        for chunk in deduped.chunks(DELTA_ENTITY_CHUNK) {
            if !is_full {
                let uids: Vec<&EntityUid> = chunk.iter().map(|e| &e.uid).collect();
                let mut idx = 1;
                let mut vals = Vec::with_capacity(uids.len() * 2);
                let cond = build_uid_conds(
                    backend,
                    &uids,
                    "entity_type",
                    "entity_id",
                    &mut idx,
                    &mut vals,
                );
                tx.execute_raw(Statement::from_sql_and_values(
                    backend,
                    format!("DELETE FROM {table} WHERE {cond}"),
                    vals,
                ))
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!("apply_delta del entity failed: {err}"))
                })?;
            }
            let mut idx = 1;
            let mut row_phs = Vec::with_capacity(chunk.len());
            let mut vals = Vec::with_capacity(chunk.len() * 14);
            for entity in chunk {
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
                row_phs.push(row_placeholders(backend, 14, &mut idx));
                vals.extend([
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
                ]);
            }
            let ins_sql = format!(
                "INSERT INTO {table} (entity_type, entity_id, attrs_json, metadata_json, status, replaced_by_type, replaced_by_id, revision, created_at, created_by_id, created_by_type, updated_at, updated_by_id, updated_by_type) VALUES {}",
                row_phs.join(", ")
            );
            tx.execute_raw(Statement::from_sql_and_values(backend, ins_sql, vals))
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!("apply_delta ins entity failed: {err}"))
                })?;
        }
        Ok(())
    }

    async fn apply_edges_batch<C: ConnectionTrait>(
        &self,
        tx: &C,
        backend: DbBackend,
        edges: &[StoredEdge],
        is_full: bool,
        now: i64,
        rev: i64,
    ) -> Result<(), AuthzError> {
        let table = &self.tables.edges;
        let deduped = dedup_last(edges, |e| (&e.child, &e.parent));
        for chunk in deduped.chunks(DELTA_EDGE_CHUNK) {
            if !is_full {
                let pairs: Vec<(&EntityUid, &EntityUid)> =
                    chunk.iter().map(|e| (&e.child, &e.parent)).collect();
                let mut idx = 1;
                let mut vals = Vec::with_capacity(pairs.len() * 4);
                let cond = build_edge_pk_conds(backend, &pairs, &mut idx, &mut vals);
                tx.execute_raw(Statement::from_sql_and_values(
                    backend,
                    format!("DELETE FROM {table} WHERE {cond}"),
                    vals,
                ))
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!("apply_delta del edge failed: {err}"))
                })?;
            }
            let mut idx = 1;
            let mut row_phs = Vec::with_capacity(chunk.len());
            let mut vals = Vec::with_capacity(chunk.len() * 15);
            for edge in chunk {
                row_phs.push(row_placeholders(backend, 15, &mut idx));
                vals.extend([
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
                ]);
            }
            let ins_sql = format!(
                "INSERT INTO {table} (child_type, child_id, parent_type, parent_id, expires_at_us, granted_by_type, granted_by_id, reason, revision, created_at, created_by_id, created_by_type, updated_at, updated_by_id, updated_by_type) VALUES {}",
                row_phs.join(", ")
            );
            tx.execute_raw(Statement::from_sql_and_values(backend, ins_sql, vals))
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!("apply_delta ins edge failed: {err}"))
                })?;
        }
        Ok(())
    }

    async fn apply_policies_batch<C: ConnectionTrait>(
        &self,
        tx: &C,
        backend: DbBackend,
        policies: &[StoredPolicy],
        is_full: bool,
        now: i64,
        rev: i64,
    ) -> Result<(), AuthzError> {
        if policies.is_empty() {
            return Ok(());
        }
        let table = &self.tables.policies;
        if !is_full {
            tx.execute_raw(Statement::from_string(
                backend,
                format!("DELETE FROM {table}"),
            ))
            .await
            .map_err(|err| {
                AuthzError::Unavailable(format!("apply_delta clear policies failed: {err}"))
            })?;
        }
        let deduped = dedup_last(policies, |p| p.id.as_str());
        for chunk in deduped.chunks(DELTA_POLICY_CHUNK) {
            let mut idx = 1;
            let mut row_phs = Vec::with_capacity(chunk.len());
            let mut vals = Vec::with_capacity(chunk.len() * 10);
            for policy in chunk {
                row_phs.push(row_placeholders(backend, 10, &mut idx));
                vals.extend([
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
                ]);
            }
            let ins_sql = format!(
                "INSERT INTO {table} (policy_id, source, revision, enabled, created_at, created_by_id, created_by_type, updated_at, updated_by_id, updated_by_type) VALUES {}",
                row_phs.join(", ")
            );
            tx.execute_raw(Statement::from_sql_and_values(backend, ins_sql, vals))
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!("apply_delta ins policy failed: {err}"))
                })?;
        }
        Ok(())
    }

    pub(super) async fn apply_delta_impl(&self, delta: &StoreDelta) -> Result<(), AuthzError> {
        let backend = self.db.get_database_backend();
        let tx = self.db.begin().await.map_err(|err| {
            AuthzError::Unavailable(format!("begin apply_delta tx failed: {err}"))
        })?;
        let current = self.authoritative_revision_on(&tx, backend).await?;
        if delta.revision <= current {
            tx.commit().await.map_err(|err| {
                AuthzError::Unavailable(format!("commit noop apply_delta tx failed: {err}"))
            })?;
            return Ok(());
        }
        let now = now_utc_us();
        let rev = delta.revision as i64;
        if delta.is_full {
            for (table, label) in [
                (&self.tables.entities, "entities"),
                (&self.tables.edges, "edges"),
                (&self.tables.policies, "policies"),
            ] {
                tx.execute_raw(Statement::from_string(
                    backend,
                    format!("DELETE FROM {table}"),
                ))
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!("apply_delta clear {label} failed: {err}"))
                })?;
            }
        } else {
            self.apply_soft_deletes(&tx, backend, delta, now, rev)
                .await?;
        }
        self.apply_entities_batch(&tx, backend, &delta.entities, delta.is_full, now, rev)
            .await?;
        self.apply_edges_batch(&tx, backend, &delta.edges, delta.is_full, now, rev)
            .await?;
        self.apply_policies_batch(&tx, backend, &delta.policies, delta.is_full, now, rev)
            .await?;
        self.set_authoritative_revision_on(&tx, backend, delta.revision, now)
            .await?;
        tx.commit().await.map_err(|err| {
            AuthzError::Unavailable(format!("commit apply_delta tx failed: {err}"))
        })?;
        Ok(())
    }
}
