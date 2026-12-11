use super::SqlEntityStore;
use crate::auth::engine::audit_sql::SqlAuthzAuditSink;
use crate::auth::engine::store::{now_utc_us, EntityStatus, StoredEntity};
use kxed_core::audit::{Actor, AuthzChangeEvent, AuthzChangeKind};
use kxed_core::auth::{AuthzError, EntityUid};
use sea_orm::{ConnectionTrait, Statement, TransactionTrait, Value as SeaValue};
use std::collections::{HashMap, HashSet};

const CLOSURE_QUERY_CHUNK_SIZE: usize = 200;

impl SqlEntityStore {
    pub(super) async fn load_closure_impl(
        &self,
        roots: &[EntityUid],
        now_us: i64,
    ) -> Result<Vec<StoredEntity>, AuthzError> {
        let backend = self.db.get_database_backend();
        let entities = &self.tables.entities;
        let edges = &self.tables.edges;

        let mut visited: HashSet<EntityUid> = HashSet::with_capacity(roots.len().saturating_mul(4));
        let mut frontier: Vec<EntityUid> = Vec::with_capacity(roots.len());
        for root in roots {
            if visited.insert(root.clone()) {
                frontier.push(root.clone());
            }
        }
        let mut result = Vec::with_capacity(frontier.len().saturating_mul(2));

        while !frontier.is_empty() {
            let mut loaded_entities: HashMap<EntityUid, StoredEntity> =
                HashMap::with_capacity(frontier.len());
            let mut loaded_edges: HashMap<EntityUid, Vec<EntityUid>> =
                HashMap::with_capacity(frontier.len());

            for chunk in frontier.chunks(CLOSURE_QUERY_CHUNK_SIZE) {
                let mut ent_conds = Vec::with_capacity(chunk.len());
                let mut ent_vals = Vec::with_capacity(chunk.len() * 2);
                for (idx, uid) in chunk.iter().enumerate() {
                    let p_ty = Self::placeholder(backend, idx * 2 + 1);
                    let p_id = Self::placeholder(backend, idx * 2 + 2);
                    ent_conds.push(format!("(entity_type = {p_ty} AND entity_id = {p_id})"));
                    ent_vals.push(SeaValue::from(uid.entity_type().to_owned()));
                    ent_vals.push(SeaValue::from(uid.id().to_owned()));
                }
                let entity_sql = format!(
                    "SELECT entity_type, entity_id, attrs_json, metadata_json, status, replaced_by_type, replaced_by_id \
                     FROM {entities} WHERE deleted_at IS NULL AND ({})",
                    ent_conds.join(" OR ")
                );
                let entity_stmt = Statement::from_sql_and_values(backend, entity_sql, ent_vals);

                let mut edge_conds = Vec::with_capacity(chunk.len());
                let mut edge_vals = Vec::with_capacity(chunk.len() * 2 + 1);
                let p_now = Self::placeholder(backend, 1);
                edge_vals.push(SeaValue::from(now_us));
                for (idx, uid) in chunk.iter().enumerate() {
                    let p_ty = Self::placeholder(backend, idx * 2 + 2);
                    let p_id = Self::placeholder(backend, idx * 2 + 3);
                    edge_conds.push(format!("(child_type = {p_ty} AND child_id = {p_id})"));
                    edge_vals.push(SeaValue::from(uid.entity_type().to_owned()));
                    edge_vals.push(SeaValue::from(uid.id().to_owned()));
                }
                let edge_sql = format!(
                    "SELECT child_type, child_id, parent_type, parent_id FROM {edges} \
                     WHERE deleted_at IS NULL AND (expires_at_us IS NULL OR expires_at_us > {p_now}) \
                     AND ({})",
                    edge_conds.join(" OR ")
                );
                let edge_stmt = Statement::from_sql_and_values(backend, edge_sql, edge_vals);

                let (ent_rows, edge_rows) = tokio::try_join!(
                    async {
                        self.db.query_all_raw(entity_stmt).await.map_err(|err| {
                            AuthzError::Unavailable(format!("load entity failed: {err}"))
                        })
                    },
                    async {
                        self.db.query_all_raw(edge_stmt).await.map_err(|err| {
                            AuthzError::Unavailable(format!("load edges failed: {err}"))
                        })
                    },
                )?;
                for row in &ent_rows {
                    let parsed = Self::parse_entity_row(row)?;
                    loaded_entities.insert(parsed.uid.clone(), parsed);
                }
                for erow in edge_rows {
                    let c_ty: String = erow.try_get("", "child_type").map_err(|e| {
                        AuthzError::Internal(format!("invalid edge child_type column: {e}"))
                    })?;
                    let c_id: String = erow.try_get("", "child_id").map_err(|e| {
                        AuthzError::Internal(format!("invalid edge child_id column: {e}"))
                    })?;
                    let p_ty: String = erow.try_get("", "parent_type").map_err(|e| {
                        AuthzError::Internal(format!("invalid edge parent_type column: {e}"))
                    })?;
                    let p_id: String = erow.try_get("", "parent_id").map_err(|e| {
                        AuthzError::Internal(format!("invalid edge parent_id column: {e}"))
                    })?;
                    let child_uid = EntityUid::new(c_ty, c_id)?;
                    let parent_uid = EntityUid::new(p_ty, p_id)?;
                    loaded_edges.entry(child_uid).or_default().push(parent_uid);
                }
            }

            let mut next_frontier = Vec::new();
            for uid in frontier {
                let mut entity = loaded_entities
                    .remove(&uid)
                    .unwrap_or_else(|| StoredEntity::new(uid.clone()));
                if let Some(parents) = loaded_edges.remove(&uid) {
                    for parent_uid in parents {
                        if visited.insert(parent_uid.clone()) {
                            next_frontier.push(parent_uid.clone());
                        }
                        entity.parents.insert(parent_uid);
                    }
                }
                result.push(entity);
            }
            frontier = next_frontier;
        }
        Ok(result)
    }

    pub(super) async fn upsert_entity_impl(
        &self,
        entity: StoredEntity,
        actor: &Actor,
        reason: &str,
    ) -> Result<(), AuthzError> {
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
    }

    pub(super) async fn delete_entity_impl(
        &self,
        uid: &EntityUid,
        actor: &Actor,
        reason: &str,
    ) -> Result<(), AuthzError> {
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
        .map_err(|err| AuthzError::Unavailable(format!("soft delete entity failed: {err}")))?;

        for (ty_col, id_col) in [("child_type", "child_id"), ("parent_type", "parent_id")] {
            let edge_sql = format!(
                "UPDATE {edges} SET deleted_at = {}, deleted_by_id = {}, deleted_by_type = {}, updated_at = {}, revision = {} \
                 WHERE {ty_col} = {} AND {id_col} = {} AND deleted_at IS NULL",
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
                edge_sql,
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
                AuthzError::Unavailable(format!("soft delete entity edges failed: {err}"))
            })?;
        }

        let change_event =
            AuthzChangeEvent::new(AuthzChangeKind::EntityDeleted, actor, uid.clone(), reason).ok();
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
    }
}
