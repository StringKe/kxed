use super::{redis_err, validate_reason, RedisEntityStore};
use crate::auth::engine::store::{validate_edge_mutation, StoredEdge, StoredEntity};
use fred::prelude::HashesInterface;
use futures_util::future::try_join_all;
use kxed_core::audit::{Actor, AuthzChangeEvent, AuthzChangeKind};
use kxed_core::auth::{AuthzError, EntityUid};
use std::collections::HashSet;

impl RedisEntityStore {
    pub(super) async fn load_closure_impl(
        &self,
        roots: &[EntityUid],
        now_us: i64,
    ) -> Result<Vec<StoredEntity>, AuthzError> {
        let mut visited: HashSet<EntityUid> = HashSet::with_capacity(roots.len().saturating_mul(4));
        let mut frontier: Vec<EntityUid> = Vec::with_capacity(roots.len());
        for root in roots {
            if visited.insert(root.clone()) {
                frontier.push(root.clone());
            }
        }
        let mut result = Vec::with_capacity(frontier.len().saturating_mul(2));
        let entities_key = self.entities_key();

        while !frontier.is_empty() {
            let fields: Vec<String> = frontier.iter().map(ToString::to_string).collect();
            let (raw_entities, edges_per_uid) = tokio::try_join!(
                async {
                    self.client
                        .hmget::<Vec<Option<String>>, _, _>(&entities_key, fields)
                        .await
                        .map_err(|err| redis_err("hmget entities", err))
                },
                try_join_all(frontier.iter().map(|uid| {
                    self.read_records::<StoredEdge>(self.edges_key(uid), "hgetall edges")
                })),
            )?;

            let mut next_frontier = Vec::new();
            for ((uid, raw), edges) in frontier.into_iter().zip(raw_entities).zip(edges_per_uid) {
                let mut entity = match raw {
                    Some(json_str) => {
                        serde_json::from_str::<StoredEntity>(&json_str).map_err(|err| {
                            AuthzError::Internal(format!("corrupt entity json: {err}"))
                        })?
                    }
                    None => StoredEntity::new(uid),
                };
                for edge in edges {
                    if !edge.is_expired(now_us) {
                        entity.parents.insert(edge.parent);
                    }
                }
                for parent in &entity.parents {
                    if visited.insert(parent.clone()) {
                        next_frontier.push(parent.clone());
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
        validate_reason(reason)?;
        self.write_entity(&entity).await?;
        self.bump_revision().await?;

        if let Ok(mut event) = AuthzChangeEvent::new(
            AuthzChangeKind::EntityUpdated,
            actor,
            entity.uid.clone(),
            reason,
        ) {
            if let Ok(val) = serde_json::to_value(&entity) {
                event = event.with_after(val);
            }
            self.audit.record_change(event);
        }
        Ok(())
    }

    pub(super) async fn delete_entity_impl(
        &self,
        uid: &EntityUid,
        actor: &Actor,
        reason: &str,
    ) -> Result<(), AuthzError> {
        validate_reason(reason)?;
        self.cascade_delete_entity(uid).await?;
        self.bump_revision().await?;

        if let Ok(event) =
            AuthzChangeEvent::new(AuthzChangeKind::EntityDeleted, actor, uid.clone(), reason)
        {
            self.audit.record_change(event);
        }
        Ok(())
    }

    pub(super) async fn grant_edge_impl(
        &self,
        edge: StoredEdge,
        actor: &Actor,
        reason: &str,
    ) -> Result<(), AuthzError> {
        validate_edge_mutation(&edge.child, actor, reason)?;
        self.write_edge(&edge).await?;
        self.bump_revision().await?;

        if let Ok(mut event) = AuthzChangeEvent::new(
            AuthzChangeKind::EdgeGranted,
            actor,
            edge.child.clone(),
            reason,
        ) {
            if let Ok(val) = serde_json::to_value(&edge) {
                event = event.with_after(val);
            }
            self.audit.record_change(event);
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
        self.delete_edge(child, parent).await?;
        self.bump_revision().await?;

        if let Ok(event) =
            AuthzChangeEvent::new(AuthzChangeKind::EdgeRevoked, actor, child.clone(), reason)
        {
            self.audit.record_change(
                event.with_before(serde_json::json!({ "child": child, "parent": parent })),
            );
        }
        Ok(())
    }
}
