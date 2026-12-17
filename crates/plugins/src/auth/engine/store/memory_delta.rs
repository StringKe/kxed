use super::{
    classify_delta_apply, generate_authority_id, normalize_authority_id, now_utc_us,
    DeltaApplyAction, MemoryEntityStore, StoreDelta, StoredEdge, StoredEntity, StoredPolicy,
};
use kxed_core::auth::{AuthzError, EntityUid};

impl MemoryEntityStore {
    pub(super) fn authority_id_sync(&self) -> Result<String, AuthzError> {
        if let Some(id) = self.state.read().self_authority_id.clone() {
            return Ok(id);
        }
        let candidate = generate_authority_id()?;
        let mut guard = self.state.write();
        Ok(guard.self_authority_id.get_or_insert(candidate).clone())
    }

    pub(super) fn export_delta_sync(
        &self,
        since_revision: u64,
        now_us: i64,
    ) -> Result<StoreDelta, AuthzError> {
        let authority_id = Some(self.authority_id_sync()?);
        let guard = self.state.read();
        if since_revision == 0 && guard.revision == 0 {
            return Ok(StoreDelta {
                authority_id,
                revision: 0,
                is_full: true,
                ..StoreDelta::default()
            });
        }
        if guard.revision <= since_revision {
            return Ok(StoreDelta {
                authority_id,
                revision: guard.revision,
                ..StoreDelta::default()
            });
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
            return Ok(StoreDelta {
                authority_id,
                revision: guard.revision,
                is_full: true,
                entities,
                edges,
                policies,
                deleted_entities: Vec::new(),
                deleted_edges: Vec::new(),
            });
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

        Ok(StoreDelta {
            authority_id,
            revision: guard.revision,
            is_full: false,
            entities,
            edges,
            policies,
            deleted_entities,
            deleted_edges,
        })
    }

    pub(super) fn apply_delta_sync(&self, delta: &StoreDelta) -> Result<(), AuthzError> {
        let mut guard = self.state.write();
        let incoming_auth =
            normalize_authority_id(delta.authority_id.as_deref()).map(str::to_owned);
        let action = classify_delta_apply(
            guard.synced_authority_id.as_deref(),
            guard.authoritative_revision,
            incoming_auth.as_deref(),
            delta.revision,
            delta.is_full,
        )?;
        match action {
            DeltaApplyAction::Noop => return Ok(()),
            DeltaApplyAction::RecordAuthorityOnly => {
                guard.synced_authority_id = incoming_auth;
                return Ok(());
            }
            DeltaApplyAction::RebuildFull | DeltaApplyAction::Apply => {}
        }
        let rev = delta.revision;
        if delta.is_full || action == DeltaApplyAction::RebuildFull {
            guard.entities.clear();
            guard.entity_created_at.clear();
            guard.edges.clear();
            guard.edges_by_child.clear();
            guard.edges_by_parent.clear();
            guard.deleted_entities.clear();
            guard.deleted_edges.clear();
            guard.policies.clear();
        } else {
            for uid in &delta.deleted_entities {
                guard.entities.remove(uid);
                guard.entity_created_at.remove(uid);
                guard.remove_edges_for_entity(uid, None);
                guard.deleted_entities.insert(uid.clone(), rev);
            }
            for pair in &delta.deleted_edges {
                guard.remove_edge_entry(pair);
                guard.deleted_edges.insert(pair.clone(), rev);
            }
        }
        let now = now_utc_us();
        for entity in &delta.entities {
            guard.deleted_entities.remove(&entity.uid);
            let prev = guard
                .entities
                .insert(entity.uid.clone(), (entity.clone(), rev));
            if prev.is_none() {
                guard.entity_created_at.insert(entity.uid.clone(), now);
            }
        }
        for edge in &delta.edges {
            guard.upsert_edge_entry(edge.clone(), rev);
        }
        if !delta.policies.is_empty() {
            guard.policies.clear();
            for policy in &delta.policies {
                guard.policies.insert(policy.id.clone(), policy.clone());
            }
        }
        if let Some(auth) = incoming_auth {
            guard.synced_authority_id = Some(auth);
        }
        guard.authoritative_revision = rev;
        if rev > guard.revision {
            guard.revision = rev;
        }
        Ok(())
    }
}
