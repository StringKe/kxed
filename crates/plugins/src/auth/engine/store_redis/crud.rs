use super::RedisEntityStore;
use crate::auth::engine::store::{validate_edge_mutation, StoredEdge, StoredEntity};
use fred::prelude::{HashesInterface, KeysInterface};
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
                        .map_err(|err| {
                            AuthzError::Unavailable(format!("redis hmget entities failed: {err}"))
                        })
                },
                try_join_all(frontier.iter().map(|uid| {
                    let key = self.edges_key(uid);
                    async move {
                        self.client
                            .hgetall::<Vec<(String, String)>, _>(key)
                            .await
                            .map_err(|err| {
                                AuthzError::Unavailable(format!(
                                    "redis hgetall edges failed: {err}"
                                ))
                            })
                    }
                })),
            )?;

            let mut next_frontier = Vec::new();
            for ((uid, raw), edges_raw) in frontier.into_iter().zip(raw_entities).zip(edges_per_uid)
            {
                let mut entity = match raw {
                    Some(json_str) => {
                        serde_json::from_str::<StoredEntity>(&json_str).map_err(|err| {
                            AuthzError::Internal(format!("corrupt entity json: {err}"))
                        })?
                    }
                    None => StoredEntity::new(uid),
                };
                for (_, edge_json) in edges_raw {
                    if let Ok(edge) = serde_json::from_str::<StoredEdge>(&edge_json) {
                        if !edge.is_expired(now_us) {
                            entity.parents.insert(edge.parent);
                        }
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
        if reason.trim().is_empty() {
            return Err(AuthzError::Internal(
                "authorization change requires a non-empty reason".to_owned(),
            ));
        }
        let encoded = serde_json::to_string(&entity)
            .map_err(|err| AuthzError::Internal(format!("serialize entity: {err}")))?;
        let _: i64 = self
            .client
            .hset(self.entities_key(), (entity.uid.to_string(), encoded))
            .await
            .map_err(|err| AuthzError::Unavailable(format!("redis hset entity failed: {err}")))?;
        let _: i64 =
            self.client.incr(self.revision_key()).await.map_err(|err| {
                AuthzError::Unavailable(format!("redis incr revision failed: {err}"))
            })?;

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
        if reason.trim().is_empty() {
            return Err(AuthzError::Internal(
                "authorization change requires a non-empty reason".to_owned(),
            ));
        }
        let child_edges: Vec<(String, String)> = self
            .client
            .hgetall(self.edges_key(uid))
            .await
            .map_err(|err| AuthzError::Unavailable(format!("redis hgetall edges failed: {err}")))?;
        for (_, edge_json) in child_edges {
            if let Ok(edge) = serde_json::from_str::<StoredEdge>(&edge_json) {
                let _: i64 = self
                    .client
                    .hdel(self.parent_edges_key(&edge.parent), uid.to_string())
                    .await
                    .map_err(|err| {
                        AuthzError::Unavailable(format!("redis hdel parent edge failed: {err}"))
                    })?;
                let _: i64 = self
                    .client
                    .hdel(self.all_edges_key(), Self::edge_field(uid, &edge.parent))
                    .await
                    .map_err(|err| {
                        AuthzError::Unavailable(format!("redis hdel all_edges failed: {err}"))
                    })?;
            }
        }
        let parent_edges: Vec<(String, String)> = self
            .client
            .hgetall(self.parent_edges_key(uid))
            .await
            .map_err(|err| {
                AuthzError::Unavailable(format!("redis hgetall parent_edges failed: {err}"))
            })?;
        for (_, edge_json) in parent_edges {
            if let Ok(edge) = serde_json::from_str::<StoredEdge>(&edge_json) {
                let _: i64 = self
                    .client
                    .hdel(self.edges_key(&edge.child), uid.to_string())
                    .await
                    .map_err(|err| {
                        AuthzError::Unavailable(format!("redis hdel child edge failed: {err}"))
                    })?;
                let _: i64 = self
                    .client
                    .hdel(self.all_edges_key(), Self::edge_field(&edge.child, uid))
                    .await
                    .map_err(|err| {
                        AuthzError::Unavailable(format!("redis hdel all_edges failed: {err}"))
                    })?;
            }
        }
        let _: i64 = self
            .client
            .hdel(self.entities_key(), uid.to_string())
            .await
            .map_err(|err| AuthzError::Unavailable(format!("redis hdel entity failed: {err}")))?;
        let _: i64 = self
            .client
            .del(self.edges_key(uid))
            .await
            .map_err(|err| AuthzError::Unavailable(format!("redis del edges failed: {err}")))?;
        let _: i64 = self
            .client
            .del(self.parent_edges_key(uid))
            .await
            .map_err(|err| {
                AuthzError::Unavailable(format!("redis del parent_edges failed: {err}"))
            })?;
        let _: i64 =
            self.client.incr(self.revision_key()).await.map_err(|err| {
                AuthzError::Unavailable(format!("redis incr revision failed: {err}"))
            })?;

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
        let encoded = serde_json::to_string(&edge)
            .map_err(|err| AuthzError::Internal(format!("serialize edge: {err}")))?;
        let _: i64 = self
            .client
            .hset(
                self.edges_key(&edge.child),
                (edge.parent.to_string(), encoded.clone()),
            )
            .await
            .map_err(|err| AuthzError::Unavailable(format!("redis hset edge failed: {err}")))?;
        let _: i64 = self
            .client
            .hset(
                self.parent_edges_key(&edge.parent),
                (edge.child.to_string(), encoded.clone()),
            )
            .await
            .map_err(|err| {
                AuthzError::Unavailable(format!("redis hset parent edge failed: {err}"))
            })?;
        let _: i64 = self
            .client
            .hset(
                self.all_edges_key(),
                (Self::edge_field(&edge.child, &edge.parent), encoded),
            )
            .await
            .map_err(|err| {
                AuthzError::Unavailable(format!("redis hset all_edges failed: {err}"))
            })?;
        let _: i64 =
            self.client.incr(self.revision_key()).await.map_err(|err| {
                AuthzError::Unavailable(format!("redis incr revision failed: {err}"))
            })?;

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
        let _: i64 = self
            .client
            .hdel(self.edges_key(child), parent.to_string())
            .await
            .map_err(|err| AuthzError::Unavailable(format!("redis hdel edge failed: {err}")))?;
        let _: i64 = self
            .client
            .hdel(self.parent_edges_key(parent), child.to_string())
            .await
            .map_err(|err| {
                AuthzError::Unavailable(format!("redis hdel parent edge failed: {err}"))
            })?;
        let _: i64 = self
            .client
            .hdel(self.all_edges_key(), Self::edge_field(child, parent))
            .await
            .map_err(|err| {
                AuthzError::Unavailable(format!("redis hdel all_edges failed: {err}"))
            })?;
        let _: i64 =
            self.client.incr(self.revision_key()).await.map_err(|err| {
                AuthzError::Unavailable(format!("redis incr revision failed: {err}"))
            })?;

        if let Ok(event) =
            AuthzChangeEvent::new(AuthzChangeKind::EdgeRevoked, actor, child.clone(), reason)
        {
            self.audit.record_change(event);
        }
        Ok(())
    }
}
