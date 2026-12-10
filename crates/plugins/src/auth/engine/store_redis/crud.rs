use super::RedisEntityStore;
use crate::auth::engine::store::{validate_edge_mutation, StoredEdge, StoredEntity};
use fred::prelude::{HashesInterface, KeysInterface};
use kxed_core::audit::{Actor, AuthzChangeEvent, AuthzChangeKind};
use kxed_core::auth::{AuthzError, EntityUid};
use std::collections::{HashSet, VecDeque};

impl RedisEntityStore {
    pub(super) async fn load_closure_impl(
        &self,
        roots: &[EntityUid],
        now_us: i64,
    ) -> Result<Vec<StoredEntity>, AuthzError> {
        let mut visited: HashSet<EntityUid> = HashSet::new();
        let mut queue: VecDeque<EntityUid> = roots.iter().cloned().collect();
        let mut result = Vec::new();
        let entities_key = self.entities_key();

        while let Some(uid) = queue.pop_front() {
            if !visited.insert(uid.clone()) {
                continue;
            }
            let raw: Option<String> = self
                .client
                .hget(&entities_key, uid.to_string())
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!("redis hget entity failed: {err}"))
                })?;
            let mut entity = match raw {
                Some(json_str) => serde_json::from_str::<StoredEntity>(&json_str)
                    .map_err(|err| AuthzError::Internal(format!("corrupt entity json: {err}")))?,
                None => StoredEntity::new(uid.clone()),
            };

            let edges_raw: Vec<(String, String)> = self
                .client
                .hgetall(self.edges_key(&uid))
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!("redis hgetall edges failed: {err}"))
                })?;
            for (_, edge_json) in edges_raw {
                if let Ok(edge) = serde_json::from_str::<StoredEdge>(&edge_json) {
                    if !edge.is_expired(now_us) {
                        entity.parents.insert(edge.parent);
                    }
                }
            }
            for parent in &entity.parents {
                if !visited.contains(parent) {
                    queue.push_back(parent.clone());
                }
            }
            result.push(entity);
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
