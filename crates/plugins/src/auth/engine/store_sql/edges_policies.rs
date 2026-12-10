use super::SqlEntityStore;
use crate::auth::engine::audit_sql::SqlAuthzAuditSink;
use crate::auth::engine::store::{now_utc_us, validate_edge_mutation, StoredEdge, StoredPolicy};
use kxed_core::audit::{Actor, AuthzChangeEvent, AuthzChangeKind};
use kxed_core::auth::{AuthzError, EntityUid};
use sea_orm::{ConnectionTrait, Statement, TransactionTrait, Value as SeaValue};

impl SqlEntityStore {
    pub(super) async fn grant_edge_impl(
        &self,
        edge: StoredEdge,
        actor: &Actor,
        reason: &str,
    ) -> Result<(), AuthzError> {
        validate_edge_mutation(&edge.child, actor, reason)?;
        let backend = self.db.get_database_backend();
        let now = now_utc_us();
        let actor_ty = actor.entity_type().to_owned();
        let actor_id = actor.entity_id().map(str::to_owned);

        let tx =
            self.db.begin().await.map_err(|err| {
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
        .map_err(|err| AuthzError::Unavailable(format!("grant edge delete step failed: {err}")))?;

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
        .map_err(|err| AuthzError::Unavailable(format!("grant edge insert step failed: {err}")))?;

        let change_event = AuthzChangeEvent::new(
            AuthzChangeKind::EdgeGranted,
            actor,
            edge.child.clone(),
            reason,
        )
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
    }

    pub(super) async fn revoke_edge_impl(
        &self,
        child: &EntityUid,
        parent: &EntityUid,
        actor: &Actor,
        reason: &str,
    ) -> Result<(), AuthzError> {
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
            AuthzChangeEvent::new(AuthzChangeKind::EdgeRevoked, actor, child.clone(), reason).ok();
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
    }

    pub(super) async fn list_policies_impl(&self) -> Result<Vec<StoredPolicy>, AuthzError> {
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
    }

    pub(super) async fn put_policy_impl(
        &self,
        policy: StoredPolicy,
        actor: &Actor,
        reason: &str,
    ) -> Result<u64, AuthzError> {
        if reason.trim().is_empty() {
            return Err(AuthzError::Internal(
                "authorization change requires a non-empty reason".to_owned(),
            ));
        }
        let backend = self.db.get_database_backend();
        let now = now_utc_us();
        let actor_ty = actor.entity_type().to_owned();
        let actor_id = actor.entity_id().map(str::to_owned);

        let tx =
            self.db.begin().await.map_err(|err| {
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
        .map_err(|err| AuthzError::Unavailable(format!("put policy delete step failed: {err}")))?;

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
        .map_err(|err| AuthzError::Unavailable(format!("put policy insert step failed: {err}")))?;

        let change_event = EntityUid::new("Policy", policy.id.clone())
            .ok()
            .and_then(|target| {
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
    }
}
