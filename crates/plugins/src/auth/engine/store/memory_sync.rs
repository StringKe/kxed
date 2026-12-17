use super::memory::MemoryState;
use super::{validate_edge_mutation, MemoryEntityStore, StoredEdge, StoredEntity, StoredPolicy};
use kxed_core::audit::{Actor, AuthzChangeEvent, AuthzChangeKind};
use kxed_core::auth::{AuthzError, EntityUid};

impl MemoryState {
    pub(super) fn upsert_edge_entry(&mut self, edge: StoredEdge, rev: u64) {
        let key = (edge.child.clone(), edge.parent.clone());
        self.deleted_edges.remove(&key);
        self.edges_by_child
            .entry(edge.child.clone())
            .or_default()
            .insert(edge.parent.clone(), edge.expires_at_us);
        self.edges_by_parent
            .entry(edge.parent.clone())
            .or_default()
            .insert(edge.child.clone());
        self.edges.insert(key, (edge, rev));
    }

    pub(super) fn remove_edge_entry(&mut self, key: &(EntityUid, EntityUid)) -> Option<StoredEdge> {
        let prev = self.edges.remove(key).map(|(e, _)| e);
        if prev.is_some() {
            if let Some(parents) = self.edges_by_child.get_mut(&key.0) {
                parents.remove(&key.1);
                if parents.is_empty() {
                    self.edges_by_child.remove(&key.0);
                }
            }
            if let Some(children) = self.edges_by_parent.get_mut(&key.1) {
                children.remove(&key.0);
                if children.is_empty() {
                    self.edges_by_parent.remove(&key.1);
                }
            }
        }
        prev
    }

    pub(super) fn remove_edges_for_entity(
        &mut self,
        uid: &EntityUid,
        record_deleted_rev: Option<u64>,
    ) {
        if let Some(parents) = self.edges_by_child.remove(uid) {
            for parent in parents.into_keys() {
                if let Some(children) = self.edges_by_parent.get_mut(&parent) {
                    children.remove(uid);
                    if children.is_empty() {
                        self.edges_by_parent.remove(&parent);
                    }
                }
                let key = (uid.clone(), parent);
                self.edges.remove(&key);
                if let Some(rev) = record_deleted_rev {
                    self.deleted_edges.insert(key, rev);
                }
            }
        }
        if let Some(children) = self.edges_by_parent.remove(uid) {
            for child in children {
                if let Some(parents) = self.edges_by_child.get_mut(&child) {
                    parents.remove(uid);
                    if parents.is_empty() {
                        self.edges_by_child.remove(&child);
                    }
                }
                let key = (child, uid.clone());
                self.edges.remove(&key);
                if let Some(rev) = record_deleted_rev {
                    self.deleted_edges.insert(key, rev);
                }
            }
        }
    }
}

impl MemoryEntityStore {
    pub(super) fn grant_edge_sync(
        &self,
        edge: StoredEdge,
        actor: &Actor,
        reason: &str,
    ) -> Result<(), AuthzError> {
        validate_edge_mutation(&edge.child, actor, reason)?;
        {
            let mut guard = self.state.write();
            guard.revision += 1;
            let rev = guard.revision;
            guard.upsert_edge_entry(edge.clone(), rev);
        }
        self.record_audit(
            AuthzChangeKind::EdgeGranted,
            actor,
            edge.child.clone(),
            reason,
            None,
            serde_json::to_value(&edge).ok(),
        );
        crate::auth::engine::closure_cache::invalidate();
        Ok(())
    }

    pub(super) fn revoke_edge_sync(
        &self,
        child: &EntityUid,
        parent: &EntityUid,
        actor: &Actor,
        reason: &str,
    ) -> Result<(), AuthzError> {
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
        self.record_audit(
            AuthzChangeKind::EdgeRevoked,
            actor,
            child.clone(),
            reason,
            prev.and_then(|p| serde_json::to_value(p).ok()),
            None,
        );
        crate::auth::engine::closure_cache::invalidate();
        Ok(())
    }

    pub(super) fn list_policies_sync(&self) -> Vec<StoredPolicy> {
        let guard = self.state.read();
        guard
            .policies
            .values()
            .filter(|p| p.enabled)
            .cloned()
            .collect()
    }

    pub(super) fn put_policy_sync(
        &self,
        mut policy: StoredPolicy,
        actor: &Actor,
        reason: &str,
    ) -> Result<u64, AuthzError> {
        if reason.trim().is_empty() {
            return Err(AuthzError::Internal(
                "authorization change requires a non-empty reason".to_owned(),
            ));
        }
        let (rev, prev) = {
            let mut guard = self.state.write();
            guard.revision += 1;
            policy.revision = guard.revision;
            let prev = guard.policies.insert(policy.id.clone(), policy.clone());
            (guard.revision, prev)
        };

        if let Ok(target) = EntityUid::new("Policy", policy.id.clone()) {
            if let Ok(mut event) =
                AuthzChangeEvent::new(AuthzChangeKind::PolicyPublished, actor, target, reason)
            {
                if let Some(prev) = prev {
                    if let Ok(val) = serde_json::to_value(prev) {
                        event = event.with_before(val);
                    }
                }
                if let Ok(val) = serde_json::to_value(&policy) {
                    event = event.with_after(val);
                }
                self.audit.record_change(event);
            }
        }
        Ok(rev)
    }

    pub(super) fn list_entities_by_type_sync(&self, entity_type: &str) -> Vec<StoredEntity> {
        let guard = self.state.read();
        let mut out: Vec<StoredEntity> = guard
            .entities
            .values()
            .filter(|(e, _)| e.uid.entity_type() == entity_type)
            .map(|(e, _)| e.clone())
            .collect();
        out.sort_by(|a, b| a.uid.cmp(&b.uid));
        out
    }

    pub(super) fn list_edges_by_child_sync(
        &self,
        child: &EntityUid,
        now_us: i64,
    ) -> Vec<StoredEdge> {
        let guard = self.state.read();
        let Some(parents) = guard.edges_by_child.get(child) else {
            return Vec::new();
        };
        let mut out: Vec<StoredEdge> = parents
            .iter()
            .filter(|(_, exp)| exp.is_none_or(|e| e > now_us))
            .filter_map(|(parent, _)| {
                guard
                    .edges
                    .get(&(child.clone(), parent.clone()))
                    .map(|(edge, _)| edge.clone())
            })
            .collect();
        out.sort_by(|a, b| a.parent.cmp(&b.parent));
        out
    }

    pub(super) fn list_edges_by_parent_sync(
        &self,
        parent: &EntityUid,
        now_us: i64,
    ) -> Vec<StoredEdge> {
        let guard = self.state.read();
        let Some(children) = guard.edges_by_parent.get(parent) else {
            return Vec::new();
        };
        let mut out: Vec<StoredEdge> = children
            .iter()
            .filter_map(|child| {
                guard
                    .edges
                    .get(&(child.clone(), parent.clone()))
                    .filter(|(edge, _)| !edge.is_expired(now_us))
                    .map(|(edge, _)| edge.clone())
            })
            .collect();
        out.sort_by(|a, b| a.child.cmp(&b.child));
        out
    }
}
