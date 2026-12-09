//! Redis `EntityStore` 后端（基于 `fred` 客户端，支持多实例共享实体与策略快照）。

use crate::auth::engine::audit::{AuthzAuditSink, TracingAuthzAuditSink};
use crate::auth::engine::store::{
    validate_edge_mutation, EntityStore, StoreDelta, StoredEdge, StoredEntity, StoredPolicy,
};
use fred::prelude::{Client as RedisClient, HashesInterface, KeysInterface};
use kxed_core::audit::{Actor, AuthzChangeEvent, AuthzChangeKind};
use kxed_core::auth::{AuthzError, BoxFuture, EntityUid};
use std::collections::{HashSet, VecDeque};
use std::sync::Arc;

/// 基于 Redis Hash/Key 的 `EntityStore` 后端。
pub struct RedisEntityStore {
    client: RedisClient,
    prefix: String,
    audit: Arc<dyn AuthzAuditSink>,
}

impl RedisEntityStore {
    pub fn new(client: RedisClient, prefix: impl Into<String>) -> Self {
        Self {
            client,
            prefix: prefix.into(),
            audit: Arc::new(TracingAuthzAuditSink),
        }
    }

    pub fn with_audit_sink(mut self, audit: Arc<dyn AuthzAuditSink>) -> Self {
        self.audit = audit;
        self
    }

    fn entities_key(&self) -> String {
        format!("{}:authz:entities", self.prefix)
    }

    fn edges_key(&self, child: &EntityUid) -> String {
        format!("{}:authz:edges:{child}", self.prefix)
    }

    fn parent_edges_key(&self, parent: &EntityUid) -> String {
        format!("{}:authz:parent_edges:{parent}", self.prefix)
    }

    fn all_edges_key(&self) -> String {
        format!("{}:authz:all_edges", self.prefix)
    }

    fn edge_field(child: &EntityUid, parent: &EntityUid) -> String {
        format!("{child}\0{parent}")
    }

    fn policies_key(&self) -> String {
        format!("{}:authz:policies", self.prefix)
    }

    fn revision_key(&self) -> String {
        format!("{}:authz:revision", self.prefix)
    }
}

impl EntityStore for RedisEntityStore {
    fn load_closure<'a>(
        &'a self,
        roots: &'a [EntityUid],
        now_us: i64,
    ) -> BoxFuture<'a, Result<Vec<StoredEntity>, AuthzError>> {
        Box::pin(async move {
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
                    .map_err(|err| AuthzError::Unavailable(format!("redis hget entity failed: {err}")))?;
                let mut entity = match raw {
                    Some(json_str) => serde_json::from_str::<StoredEntity>(&json_str)
                        .map_err(|err| AuthzError::Internal(format!("corrupt entity json: {err}")))?,
                    None => StoredEntity::new(uid.clone()),
                };

                let edges_raw: Vec<(String, String)> = self
                    .client
                    .hgetall(self.edges_key(&uid))
                    .await
                    .map_err(|err| AuthzError::Unavailable(format!("redis hgetall edges failed: {err}")))?;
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
        })
    }

    fn upsert_entity<'a>(
        &'a self,
        entity: StoredEntity,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), AuthzError>> {
        Box::pin(async move {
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
            let _: i64 = self
                .client
                .incr(self.revision_key())
                .await
                .map_err(|err| AuthzError::Unavailable(format!("redis incr revision failed: {err}")))?;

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
        })
    }

    fn delete_entity<'a>(
        &'a self,
        uid: &'a EntityUid,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), AuthzError>> {
        Box::pin(async move {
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
            let _: i64 = self
                .client
                .incr(self.revision_key())
                .await
                .map_err(|err| AuthzError::Unavailable(format!("redis incr revision failed: {err}")))?;

            if let Ok(event) =
                AuthzChangeEvent::new(AuthzChangeKind::EntityDeleted, actor, uid.clone(), reason)
            {
                self.audit.record_change(event);
            }
            Ok(())
        })
    }

    fn grant_edge<'a>(
        &'a self,
        edge: StoredEdge,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), AuthzError>> {
        Box::pin(async move {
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
            let _: i64 = self
                .client
                .incr(self.revision_key())
                .await
                .map_err(|err| AuthzError::Unavailable(format!("redis incr revision failed: {err}")))?;

            if let Ok(mut event) =
                AuthzChangeEvent::new(AuthzChangeKind::EdgeGranted, actor, edge.child.clone(), reason)
            {
                if let Ok(val) = serde_json::to_value(&edge) {
                    event = event.with_after(val);
                }
                self.audit.record_change(event);
            }
            Ok(())
        })
    }

    fn revoke_edge<'a>(
        &'a self,
        child: &'a EntityUid,
        parent: &'a EntityUid,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), AuthzError>> {
        Box::pin(async move {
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
            let _: i64 = self
                .client
                .incr(self.revision_key())
                .await
                .map_err(|err| AuthzError::Unavailable(format!("redis incr revision failed: {err}")))?;

            if let Ok(event) =
                AuthzChangeEvent::new(AuthzChangeKind::EdgeRevoked, actor, child.clone(), reason)
            {
                self.audit.record_change(event);
            }
            Ok(())
        })
    }

    fn list_policies<'a>(&'a self) -> BoxFuture<'a, Result<Vec<StoredPolicy>, AuthzError>> {
        Box::pin(async move {
            let entries: Vec<(String, String)> = self
                .client
                .hgetall(self.policies_key())
                .await
                .map_err(|err| AuthzError::Unavailable(format!("redis hgetall policies failed: {err}")))?;
            let mut out = Vec::new();
            for (_, raw) in entries {
                if let Ok(policy) = serde_json::from_str::<StoredPolicy>(&raw) {
                    if policy.enabled {
                        out.push(policy);
                    }
                }
            }
            Ok(out)
        })
    }

    fn put_policy<'a>(
        &'a self,
        mut policy: StoredPolicy,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<u64, AuthzError>> {
        Box::pin(async move {
            if reason.trim().is_empty() {
                return Err(AuthzError::Internal(
                    "authorization change requires a non-empty reason".to_owned(),
                ));
            }
            let rev: i64 = self
                .client
                .incr(self.revision_key())
                .await
                .map_err(|err| AuthzError::Unavailable(format!("redis incr revision failed: {err}")))?;
            policy.revision = rev.max(0) as u64;
            let encoded = serde_json::to_string(&policy)
                .map_err(|err| AuthzError::Internal(format!("serialize policy: {err}")))?;
            let _: i64 = self
                .client
                .hset(self.policies_key(), (policy.id.clone(), encoded))
                .await
                .map_err(|err| AuthzError::Unavailable(format!("redis hset policy failed: {err}")))?;

            if let Ok(target) = EntityUid::new("Policy", policy.id.clone()) {
                if let Ok(event) =
                    AuthzChangeEvent::new(AuthzChangeKind::PolicyPublished, actor, target, reason)
                {
                    self.audit.record_change(event);
                }
            }
            Ok(policy.revision)
        })
    }

    fn current_revision<'a>(&'a self) -> BoxFuture<'a, Result<u64, AuthzError>> {
        Box::pin(async move {
            let rev: Option<i64> = self
                .client
                .get(self.revision_key())
                .await
                .map_err(|err| AuthzError::Unavailable(format!("redis get revision failed: {err}")))?;
            Ok(rev.unwrap_or(0).max(0) as u64)
        })
    }

    fn list_entities_by_type<'a>(
        &'a self,
        entity_type: &'a str,
    ) -> BoxFuture<'a, Result<Vec<StoredEntity>, AuthzError>> {
        Box::pin(async move {
            let entries: Vec<(String, String)> = self
                .client
                .hgetall(self.entities_key())
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!("redis hgetall entities failed: {err}"))
                })?;
            let mut out = Vec::new();
            for (_, raw) in entries {
                if let Ok(entity) = serde_json::from_str::<StoredEntity>(&raw) {
                    if entity.uid.entity_type() == entity_type {
                        out.push(entity);
                    }
                }
            }
            out.sort_by(|a, b| a.uid.cmp(&b.uid));
            Ok(out)
        })
    }

    fn list_edges_by_child<'a>(
        &'a self,
        child: &'a EntityUid,
        now_us: i64,
    ) -> BoxFuture<'a, Result<Vec<StoredEdge>, AuthzError>> {
        Box::pin(async move {
            let entries: Vec<(String, String)> = self
                .client
                .hgetall(self.edges_key(child))
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!("redis hgetall child edges failed: {err}"))
                })?;
            let mut out = Vec::new();
            for (_, raw) in entries {
                if let Ok(edge) = serde_json::from_str::<StoredEdge>(&raw) {
                    if !edge.is_expired(now_us) {
                        out.push(edge);
                    }
                }
            }
            out.sort_by(|a, b| a.parent.cmp(&b.parent));
            Ok(out)
        })
    }

    fn list_edges_by_parent<'a>(
        &'a self,
        parent: &'a EntityUid,
        now_us: i64,
    ) -> BoxFuture<'a, Result<Vec<StoredEdge>, AuthzError>> {
        Box::pin(async move {
            let entries: Vec<(String, String)> = self
                .client
                .hgetall(self.parent_edges_key(parent))
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!("redis hgetall parent edges failed: {err}"))
                })?;
            let mut out = Vec::new();
            for (_, raw) in entries {
                if let Ok(edge) = serde_json::from_str::<StoredEdge>(&raw) {
                    if !edge.is_expired(now_us) {
                        out.push(edge);
                    }
                }
            }
            out.sort_by(|a, b| a.child.cmp(&b.child));
            Ok(out)
        })
    }

    fn export_delta<'a>(
        &'a self,
        since_revision: u64,
        now_us: i64,
    ) -> BoxFuture<'a, Result<StoreDelta, AuthzError>> {
        Box::pin(async move {
            let revision = self.current_revision().await?;
            if revision <= since_revision {
                return Ok(StoreDelta {
                    revision,
                    ..StoreDelta::default()
                });
            }
            let entity_entries: Vec<(String, String)> = self
                .client
                .hgetall(self.entities_key())
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!("redis hgetall entities failed: {err}"))
                })?;
            let mut entities = Vec::new();
            for (_, raw) in entity_entries {
                if let Ok(entity) = serde_json::from_str::<StoredEntity>(&raw) {
                    entities.push(entity);
                }
            }
            entities.sort_by(|a, b| a.uid.cmp(&b.uid));

            let edge_entries: Vec<(String, String)> = self
                .client
                .hgetall(self.all_edges_key())
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!("redis hgetall all_edges failed: {err}"))
                })?;
            let mut edges = Vec::new();
            for (_, raw) in edge_entries {
                if let Ok(edge) = serde_json::from_str::<StoredEdge>(&raw) {
                    if !edge.is_expired(now_us) {
                        edges.push(edge);
                    }
                }
            }
            edges.sort_by(|a, b| (&a.child, &a.parent).cmp(&(&b.child, &b.parent)));

            let policies = self.list_policies().await?;
            Ok(StoreDelta {
                revision,
                is_full: true,
                entities,
                edges,
                policies,
                deleted_entities: Vec::new(),
                deleted_edges: Vec::new(),
            })
        })
    }

    fn apply_delta<'a>(
        &'a self,
        delta: &'a StoreDelta,
    ) -> BoxFuture<'a, Result<(), AuthzError>> {
        Box::pin(async move {
            let current = self.current_revision().await?;
            if delta.revision <= current {
                return Ok(());
            }
            if delta.is_full {
                let existing_edges: Vec<(String, String)> = self
                    .client
                    .hgetall(self.all_edges_key())
                    .await
                    .map_err(|err| {
                        AuthzError::Unavailable(format!("redis hgetall all_edges failed: {err}"))
                    })?;
                for (_, raw) in existing_edges {
                    if let Ok(edge) = serde_json::from_str::<StoredEdge>(&raw) {
                        let _: i64 = self
                            .client
                            .del(self.edges_key(&edge.child))
                            .await
                            .map_err(|err| {
                                AuthzError::Unavailable(format!("redis del edges failed: {err}"))
                            })?;
                        let _: i64 = self
                            .client
                            .del(self.parent_edges_key(&edge.parent))
                            .await
                            .map_err(|err| {
                                AuthzError::Unavailable(format!(
                                    "redis del parent_edges failed: {err}"
                                ))
                            })?;
                    }
                }
                let _: i64 = self
                    .client
                    .del(self.entities_key())
                    .await
                    .map_err(|err| {
                        AuthzError::Unavailable(format!("redis del entities failed: {err}"))
                    })?;
                let _: i64 = self
                    .client
                    .del(self.all_edges_key())
                    .await
                    .map_err(|err| {
                        AuthzError::Unavailable(format!("redis del all_edges failed: {err}"))
                    })?;
                if !delta.policies.is_empty() {
                    let _: i64 = self
                        .client
                        .del(self.policies_key())
                        .await
                        .map_err(|err| {
                            AuthzError::Unavailable(format!("redis del policies failed: {err}"))
                        })?;
                }
            } else {
                for uid in &delta.deleted_entities {
                    let _: i64 = self
                        .client
                        .hdel(self.entities_key(), uid.to_string())
                        .await
                        .map_err(|err| {
                            AuthzError::Unavailable(format!("redis hdel entity failed: {err}"))
                        })?;
                }
                for (child, parent) in &delta.deleted_edges {
                    let _: i64 = self
                        .client
                        .hdel(self.edges_key(child), parent.to_string())
                        .await
                        .map_err(|err| {
                            AuthzError::Unavailable(format!("redis hdel edge failed: {err}"))
                        })?;
                    let _: i64 = self
                        .client
                        .hdel(self.parent_edges_key(parent), child.to_string())
                        .await
                        .map_err(|err| {
                            AuthzError::Unavailable(format!(
                                "redis hdel parent edge failed: {err}"
                            ))
                        })?;
                    let _: i64 = self
                        .client
                        .hdel(self.all_edges_key(), Self::edge_field(child, parent))
                        .await
                        .map_err(|err| {
                            AuthzError::Unavailable(format!(
                                "redis hdel all_edges failed: {err}"
                            ))
                        })?;
                }
            }

            for entity in &delta.entities {
                let encoded = serde_json::to_string(entity)
                    .map_err(|err| AuthzError::Internal(format!("serialize entity: {err}")))?;
                let _: i64 = self
                    .client
                    .hset(self.entities_key(), (entity.uid.to_string(), encoded))
                    .await
                    .map_err(|err| {
                        AuthzError::Unavailable(format!("redis hset entity failed: {err}"))
                    })?;
            }
            for edge in &delta.edges {
                let encoded = serde_json::to_string(edge)
                    .map_err(|err| AuthzError::Internal(format!("serialize edge: {err}")))?;
                let _: i64 = self
                    .client
                    .hset(
                        self.edges_key(&edge.child),
                        (edge.parent.to_string(), encoded.clone()),
                    )
                    .await
                    .map_err(|err| {
                        AuthzError::Unavailable(format!("redis hset edge failed: {err}"))
                    })?;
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
            }
            if !delta.policies.is_empty() {
                let _: i64 = self
                    .client
                    .del(self.policies_key())
                    .await
                    .map_err(|err| {
                        AuthzError::Unavailable(format!("redis del policies failed: {err}"))
                    })?;
                for policy in &delta.policies {
                    let encoded = serde_json::to_string(policy)
                        .map_err(|err| AuthzError::Internal(format!("serialize policy: {err}")))?;
                    let _: i64 = self
                        .client
                        .hset(self.policies_key(), (policy.id.clone(), encoded))
                        .await
                        .map_err(|err| {
                            AuthzError::Unavailable(format!("redis hset policy failed: {err}"))
                        })?;
                }
            }
            let _: () = self
                .client
                .set(self.revision_key(), delta.revision as i64, None, None, false)
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!("redis set revision failed: {err}"))
                })?;
            Ok(())
        })
    }
}
