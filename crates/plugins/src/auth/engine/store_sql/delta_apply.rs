use super::SqlEntityStore;
use super::delta_sql::{
    DELTA_EDGE_CHUNK, DELTA_ENTITY_CHUNK, DELTA_POLICY_CHUNK, build_edge_pk_conds, build_uid_conds,
    dedup_last, row_placeholders,
};
use crate::auth::engine::store::{
    DeltaApplyAction, EntityStatus, StoreDelta, StoredEdge, StoredEntity, StoredPolicy,
    classify_delta_apply, normalize_authority_id, now_utc_us,
};
use kxed_core::auth::{AuthzError, EntityUid};
use sea_orm::{ConnectionTrait, DbBackend, Statement, TransactionTrait, Value as SeaValue};

impl SqlEntityStore {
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
        let (current_auth, current_rev) = self.authoritative_state_on(&tx, backend).await?;
        let incoming_auth = normalize_authority_id(delta.authority_id.as_deref());
        let action = classify_delta_apply(
            current_auth.as_deref(),
            current_rev,
            incoming_auth,
            delta.revision,
            delta.is_full,
        )?;
        let now = now_utc_us();
        match action {
            DeltaApplyAction::Noop => {
                tx.commit().await.map_err(|err| {
                    AuthzError::Unavailable(format!("commit noop apply_delta tx failed: {err}"))
                })?;
                return Ok(());
            }
            DeltaApplyAction::RecordAuthorityOnly => {
                self.set_authoritative_state_on(&tx, backend, incoming_auth, current_rev, now)
                    .await?;
                tx.commit().await.map_err(|err| {
                    AuthzError::Unavailable(format!("commit authority_id tx failed: {err}"))
                })?;
                return Ok(());
            }
            DeltaApplyAction::RebuildFull | DeltaApplyAction::Apply => {}
        }
        self.reserve_revision_on(&tx, backend, delta.revision)
            .await?;
        let rev = delta.revision as i64;
        let replace_full = delta.is_full || action == DeltaApplyAction::RebuildFull;
        if replace_full {
            let tpl_table = self.tables.policy_templates_table();
            let links_table = self.tables.template_links_table();
            for (table, label) in [
                (self.tables.entities.as_str(), "entities"),
                (self.tables.edges.as_str(), "edges"),
                (self.tables.policies.as_str(), "policies"),
                (tpl_table.as_str(), "policy_templates"),
                (links_table.as_str(), "template_links"),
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
            self.apply_template_soft_deletes(&tx, backend, delta, now, rev)
                .await?;
        }
        self.apply_entities_batch(&tx, backend, &delta.entities, replace_full, now, rev)
            .await?;
        self.apply_edges_batch(&tx, backend, &delta.edges, replace_full, now, rev)
            .await?;
        self.apply_policies_batch(&tx, backend, &delta.policies, replace_full, now, rev)
            .await?;
        self.apply_policy_templates_batch(
            &tx,
            backend,
            &delta.policy_templates,
            replace_full,
            now,
            rev,
        )
        .await?;
        self.apply_template_links_batch(
            &tx,
            backend,
            &delta.template_links,
            replace_full,
            now,
            rev,
        )
        .await?;
        let next_auth = incoming_auth.or(current_auth.as_deref());
        self.set_authoritative_state_on(&tx, backend, next_auth, delta.revision, now)
            .await?;
        tx.commit().await.map_err(|err| {
            AuthzError::Unavailable(format!("commit apply_delta tx failed: {err}"))
        })?;
        Ok(())
    }
}
