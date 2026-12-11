use super::{
    validate_edge_mutation, EntityStore, StoreDelta, StoredEdge, StoredEntity, StoredPolicy,
};
use crate::auth::engine::audit::{AuthzAuditSink, TracingAuthzAuditSink};
use kxed_core::audit::{Actor, AuthzChangeEvent, AuthzChangeKind};
use kxed_core::auth::{AuthzError, BoxFuture, EntityUid};
use parking_lot::RwLock;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::Arc;

#[derive(Default)]
pub(super) struct MemoryState {
    pub(super) entities: HashMap<EntityUid, (StoredEntity, u64)>,
    pub(super) edges: HashMap<(EntityUid, EntityUid), (StoredEdge, u64)>,
    pub(super) edges_by_child: HashMap<EntityUid, HashMap<EntityUid, Option<i64>>>,
    pub(super) edges_by_parent: HashMap<EntityUid, HashSet<EntityUid>>,
    pub(super) policies: BTreeMap<String, StoredPolicy>,
    pub(super) deleted_entities: HashMap<EntityUid, u64>,
    pub(super) deleted_edges: HashMap<(EntityUid, EntityUid), u64>,
    pub(super) revision: u64,
    pub(super) authoritative_revision: u64,
}

/// 单机原生内存 `EntityStore`，线程安全、零外部依赖，适合测试与轻量部署。
pub struct MemoryEntityStore {
    pub(super) state: RwLock<MemoryState>,
    pub(super) audit: Arc<dyn AuthzAuditSink>,
}

impl Default for MemoryEntityStore {
    fn default() -> Self {
        Self::new()
    }
}

impl MemoryEntityStore {
    pub fn new() -> Self {
        Self {
            state: RwLock::new(MemoryState::default()),
            audit: Arc::new(TracingAuthzAuditSink),
        }
    }

    pub fn with_audit_sink(mut self, audit: Arc<dyn AuthzAuditSink>) -> Self {
        self.audit = audit;
        self
    }

    /// 便捷同步插入实体（供单机初始化与测试夹具使用，不走异步）。
    pub fn insert_entity_sync(&self, entity: StoredEntity) {
        let mut guard = self.state.write();
        guard.revision += 1;
        let rev = guard.revision;
        guard.deleted_entities.remove(&entity.uid);
        guard.entities.insert(entity.uid.clone(), (entity, rev));
        crate::auth::engine::closure_cache::invalidate();
    }

    /// 便捷同步插入边（供测试夹具使用）。
    pub fn insert_edge_sync(&self, edge: StoredEdge) {
        let mut guard = self.state.write();
        guard.revision += 1;
        let rev = guard.revision;
        guard.upsert_edge_entry(edge, rev);
        crate::auth::engine::closure_cache::invalidate();
    }
}

impl EntityStore for MemoryEntityStore {
    fn load_closure<'a>(
        &'a self,
        roots: &'a [EntityUid],
        now_us: i64,
    ) -> BoxFuture<'a, Result<Vec<StoredEntity>, AuthzError>> {
        Box::pin(async move {
            let guard = self.state.read();
            let mut visited: HashSet<EntityUid> = HashSet::new();
            let mut queue: VecDeque<EntityUid> = roots.iter().cloned().collect();
            let mut result = Vec::new();

            while let Some(uid) = queue.pop_front() {
                if !visited.insert(uid.clone()) {
                    continue;
                }
                let mut entity = guard
                    .entities
                    .get(&uid)
                    .map(|(e, _)| e.clone())
                    .unwrap_or_else(|| StoredEntity::new(uid.clone()));

                // 合并未过期的授权边作为父实体（O(deg(uid)) 邻接索引查表）。
                if let Some(parents) = guard.edges_by_child.get(&uid) {
                    for (parent, expires_at_us) in parents {
                        if expires_at_us.is_none_or(|exp| exp > now_us) {
                            entity.parents.insert(parent.clone());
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
            let (before, change_kind) = {
                let mut guard = self.state.write();
                guard.revision += 1;
                let rev = guard.revision;
                guard.deleted_entities.remove(&entity.uid);
                let prev = guard
                    .entities
                    .insert(entity.uid.clone(), (entity.clone(), rev))
                    .map(|(e, _)| e);
                let kind = if prev.is_some() {
                    AuthzChangeKind::EntityUpdated
                } else {
                    AuthzChangeKind::EntityCreated
                };
                (prev, kind)
            };

            if let Ok(mut event) =
                AuthzChangeEvent::new(change_kind, actor, entity.uid.clone(), reason)
            {
                if let Some(prev) = before {
                    if let Ok(val) = serde_json::to_value(prev) {
                        event = event.with_before(val);
                    }
                }
                if let Ok(val) = serde_json::to_value(&entity) {
                    event = event.with_after(val);
                }
                self.audit.record_change(event);
            }
            crate::auth::engine::closure_cache::invalidate();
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
            let prev = {
                let mut guard = self.state.write();
                guard.revision += 1;
                let rev = guard.revision;
                guard.remove_edges_for_entity(uid, Some(rev));
                let prev = guard.entities.remove(uid).map(|(e, _)| e);
                if prev.is_some() {
                    guard.deleted_entities.insert(uid.clone(), rev);
                }
                prev
            };

            if let Ok(mut event) =
                AuthzChangeEvent::new(AuthzChangeKind::EntityDeleted, actor, uid.clone(), reason)
            {
                if let Some(prev) = prev {
                    if let Ok(val) = serde_json::to_value(prev) {
                        event = event.with_before(val);
                    }
                }
                self.audit.record_change(event);
            }
            crate::auth::engine::closure_cache::invalidate();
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
            {
                let mut guard = self.state.write();
                guard.revision += 1;
                let rev = guard.revision;
                guard.upsert_edge_entry(edge.clone(), rev);
            }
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
            crate::auth::engine::closure_cache::invalidate();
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
            let prev = {
                let mut guard = self.state.write();
                guard.revision += 1;
                let rev = guard.revision;
                let key = (child.clone(), parent.clone());
                let prev = guard.remove_edge_entry(&key);
                if prev.is_some() {
                    guard.deleted_edges.insert(key, rev);
                }
                prev
            };
            if let Ok(mut event) =
                AuthzChangeEvent::new(AuthzChangeKind::EdgeRevoked, actor, child.clone(), reason)
            {
                if let Some(prev) = prev {
                    if let Ok(val) = serde_json::to_value(prev) {
                        event = event.with_before(val);
                    }
                }
                self.audit.record_change(event);
            }
            crate::auth::engine::closure_cache::invalidate();
            Ok(())
        })
    }

    fn list_policies<'a>(&'a self) -> BoxFuture<'a, Result<Vec<StoredPolicy>, AuthzError>> {
        Box::pin(async move { Ok(self.list_policies_sync()) })
    }

    fn put_policy<'a>(
        &'a self,
        policy: StoredPolicy,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<u64, AuthzError>> {
        Box::pin(async move {
            let rev = self.put_policy_sync(policy, actor, reason)?;
            crate::auth::engine::closure_cache::invalidate();
            Ok(rev)
        })
    }

    fn current_revision<'a>(&'a self) -> BoxFuture<'a, Result<u64, AuthzError>> {
        Box::pin(async move { Ok(self.state.read().revision) })
    }

    fn authoritative_revision<'a>(&'a self) -> BoxFuture<'a, Result<u64, AuthzError>> {
        Box::pin(async move { Ok(self.state.read().authoritative_revision) })
    }

    fn list_entities_by_type<'a>(
        &'a self,
        entity_type: &'a str,
    ) -> BoxFuture<'a, Result<Vec<StoredEntity>, AuthzError>> {
        Box::pin(async move { Ok(self.list_entities_by_type_sync(entity_type)) })
    }

    fn list_edges_by_child<'a>(
        &'a self,
        child: &'a EntityUid,
        now_us: i64,
    ) -> BoxFuture<'a, Result<Vec<StoredEdge>, AuthzError>> {
        Box::pin(async move { Ok(self.list_edges_by_child_sync(child, now_us)) })
    }

    fn list_edges_by_parent<'a>(
        &'a self,
        parent: &'a EntityUid,
        now_us: i64,
    ) -> BoxFuture<'a, Result<Vec<StoredEdge>, AuthzError>> {
        Box::pin(async move { Ok(self.list_edges_by_parent_sync(parent, now_us)) })
    }

    fn export_delta<'a>(
        &'a self,
        since_revision: u64,
        now_us: i64,
    ) -> BoxFuture<'a, Result<StoreDelta, AuthzError>> {
        Box::pin(async move { Ok(self.export_delta_sync(since_revision, now_us)) })
    }

    fn apply_delta<'a>(&'a self, delta: &'a StoreDelta) -> BoxFuture<'a, Result<(), AuthzError>> {
        Box::pin(async move {
            self.apply_delta_sync(delta);
            crate::auth::engine::closure_cache::invalidate();
            Ok(())
        })
    }
}
