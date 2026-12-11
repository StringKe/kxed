use super::{MemoryEntityStore, StoreDelta, StoredEdge, StoredEntity, StoredPolicy};
use kxed_core::audit::{Actor, AuthzChangeEvent, AuthzChangeKind};
use kxed_core::auth::{AuthzError, EntityUid};

impl MemoryEntityStore {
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
        let mut out: Vec<StoredEdge> = guard
            .edges
            .values()
            .filter(|(edge, _)| &edge.child == child && !edge.is_expired(now_us))
            .map(|(edge, _)| edge.clone())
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
        let mut out: Vec<StoredEdge> = guard
            .edges
            .values()
            .filter(|(edge, _)| &edge.parent == parent && !edge.is_expired(now_us))
            .map(|(edge, _)| edge.clone())
            .collect();
        out.sort_by(|a, b| a.child.cmp(&b.child));
        out
    }

    pub(super) fn export_delta_sync(&self, since_revision: u64, now_us: i64) -> StoreDelta {
        let guard = self.state.read();
        if guard.revision <= since_revision {
            return StoreDelta {
                revision: guard.revision,
                ..StoreDelta::default()
            };
        }
        if since_revision == 0 {
            let mut entities: Vec<StoredEntity> =
                guard.entities.values().map(|(e, _)| e.clone()).collect();
            entities.sort_by(|a, b| a.uid.cmp(&b.uid));
            let mut edges: Vec<StoredEdge> = guard
                .edges
                .values()
                .filter(|(edge, _)| !edge.is_expired(now_us))
                .map(|(edge, _)| edge.clone())
                .collect();
            edges.sort_by(|a, b| (&a.child, &a.parent).cmp(&(&b.child, &b.parent)));
            let policies: Vec<StoredPolicy> = guard
                .policies
                .values()
                .filter(|p| p.enabled)
                .cloned()
                .collect();
            return StoreDelta {
                revision: guard.revision,
                is_full: true,
                entities,
                edges,
                policies,
                deleted_entities: Vec::new(),
                deleted_edges: Vec::new(),
            };
        }

        let mut entities: Vec<StoredEntity> = guard
            .entities
            .values()
            .filter(|(_, rev)| *rev > since_revision)
            .map(|(e, _)| e.clone())
            .collect();
        entities.sort_by(|a, b| a.uid.cmp(&b.uid));

        let mut edges: Vec<StoredEdge> = guard
            .edges
            .values()
            .filter(|(edge, rev)| *rev > since_revision && !edge.is_expired(now_us))
            .map(|(edge, _)| edge.clone())
            .collect();
        edges.sort_by(|a, b| (&a.child, &a.parent).cmp(&(&b.child, &b.parent)));

        let mut deleted_entities: Vec<EntityUid> = guard
            .deleted_entities
            .iter()
            .filter(|(_, rev)| **rev > since_revision)
            .map(|(uid, _)| uid.clone())
            .collect();
        deleted_entities.sort();

        let mut deleted_edges: Vec<(EntityUid, EntityUid)> = guard
            .deleted_edges
            .iter()
            .filter(|(_, rev)| **rev > since_revision)
            .map(|(pair, _)| pair.clone())
            .collect();
        deleted_edges.sort();

        let policy_changed = guard.policies.values().any(|p| p.revision > since_revision);
        let policies = if policy_changed {
            guard
                .policies
                .values()
                .filter(|p| p.enabled)
                .cloned()
                .collect()
        } else {
            Vec::new()
        };

        StoreDelta {
            revision: guard.revision,
            is_full: false,
            entities,
            edges,
            policies,
            deleted_entities,
            deleted_edges,
        }
    }

    pub(super) fn apply_delta_sync(&self, delta: &StoreDelta) {
        let mut guard = self.state.write();
        if delta.revision <= guard.authoritative_revision {
            return;
        }
        let rev = delta.revision;
        if delta.is_full {
            guard.entities.clear();
            guard.edges.clear();
            guard.deleted_entities.clear();
            guard.deleted_edges.clear();
            if !delta.policies.is_empty() {
                guard.policies.clear();
            }
        } else {
            for uid in &delta.deleted_entities {
                guard.entities.remove(uid);
                guard.edges.retain(|(c, p), _| c != uid && p != uid);
                guard.deleted_entities.insert(uid.clone(), rev);
            }
            for pair in &delta.deleted_edges {
                guard.edges.remove(pair);
                guard.deleted_edges.insert(pair.clone(), rev);
            }
        }
        for entity in &delta.entities {
            guard.deleted_entities.remove(&entity.uid);
            guard
                .entities
                .insert(entity.uid.clone(), (entity.clone(), rev));
        }
        for edge in &delta.edges {
            let key = (edge.child.clone(), edge.parent.clone());
            guard.deleted_edges.remove(&key);
            guard.edges.insert(key, (edge.clone(), rev));
        }
        if !delta.policies.is_empty() {
            guard.policies.clear();
            for policy in &delta.policies {
                guard.policies.insert(policy.id.clone(), policy.clone());
            }
        }
        guard.authoritative_revision = rev;
        if rev > guard.revision {
            guard.revision = rev;
        }
    }
}
