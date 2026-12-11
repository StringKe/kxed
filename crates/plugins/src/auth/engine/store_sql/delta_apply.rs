use super::SqlEntityStore;
use crate::auth::engine::store::{now_utc_us, EntityStatus, StoreDelta};
use kxed_core::auth::AuthzError;
use sea_orm::{ConnectionTrait, Statement, TransactionTrait, Value as SeaValue};

impl SqlEntityStore {
    pub(super) async fn apply_delta_impl(&self, delta: &StoreDelta) -> Result<(), AuthzError> {
        let backend = self.db.get_database_backend();
        let entities_table = &self.tables.entities;
        let edges_table = &self.tables.edges;
        let policies_table = &self.tables.policies;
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
            tx.execute_raw(Statement::from_string(
                backend,
                format!("DELETE FROM {policies_table}"),
            ))
            .await
            .map_err(|err| {
                AuthzError::Unavailable(format!("apply_delta clear policies failed: {err}"))
            })?;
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
            let del_ent_edges_sql = format!(
                "UPDATE {edges_table} SET deleted_at = {}, deleted_by_type = {}, updated_at = {}, revision = {} \
                 WHERE ((child_type = {} AND child_id = {}) OR (parent_type = {} AND parent_id = {})) AND deleted_at IS NULL",
                Self::placeholder(backend, 1),
                Self::placeholder(backend, 2),
                Self::placeholder(backend, 3),
                Self::placeholder(backend, 4),
                Self::placeholder(backend, 5),
                Self::placeholder(backend, 6),
                Self::placeholder(backend, 7),
                Self::placeholder(backend, 8),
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
                    AuthzError::Unavailable(format!("apply_delta delete entity failed: {err}"))
                })?;
                tx.execute_raw(Statement::from_sql_and_values(
                    backend,
                    del_ent_edges_sql.clone(),
                    vec![
                        SeaValue::from(now),
                        SeaValue::from(Some("sync".to_owned())),
                        SeaValue::from(now),
                        SeaValue::from(rev),
                        SeaValue::from(uid.entity_type().to_owned()),
                        SeaValue::from(uid.id().to_owned()),
                        SeaValue::from(uid.entity_type().to_owned()),
                        SeaValue::from(uid.id().to_owned()),
                    ],
                ))
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!(
                        "apply_delta cascade delete entity edges failed: {err}"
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

        self.set_authoritative_revision_on(&tx, backend, delta.revision, now)
            .await?;

        tx.commit().await.map_err(|err| {
            AuthzError::Unavailable(format!("commit apply_delta tx failed: {err}"))
        })?;
        Ok(())
    }
}
