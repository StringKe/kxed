use super::{
    classify_delta_apply, generate_authority_id, normalize_authority_id, now_utc_us,
    DeltaApplyAction, MemoryEntityStore, StoreDelta, StoredEdge, StoredEntity, StoredPolicy,
    StoredPolicyTemplate, StoredTemplateLink,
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
            let policy_templates: Vec<StoredPolicyTemplate> = guard
                .policy_templates
                .values()
                .filter(|tpl| tpl.enabled)
                .cloned()
                .collect();
            let template_links: Vec<StoredTemplateLink> = guard
                .template_links
                .values()
                .filter(|(link, _)| !link.is_expired(now_us))
                .map(|(link, _)| link.clone())
                .collect();
            return Ok(StoreDelta {
                authority_id,
                revision: guard.revision,
                is_full: true,
                entities,
                edges,
                policies,
                policy_templates,
                template_links,
                deleted_entities: Vec::new(),
                deleted_edges: Vec::new(),
                deleted_policy_templates: Vec::new(),
                deleted_template_links: Vec::new(),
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

        let policy_templates: Vec<StoredPolicyTemplate> = guard
            .policy_templates
            .values()
            .filter(|tpl| tpl.enabled && tpl.revision > since_revision)
            .cloned()
            .collect();

        let template_links: Vec<StoredTemplateLink> = guard
            .template_links
            .values()
            .filter(|(link, rev)| *rev > since_revision && !link.is_expired(now_us))
            .map(|(link, _)| link.clone())
            .collect();

        let mut deleted_policy_templates: Vec<String> = guard
            .deleted_policy_templates
            .iter()
            .filter(|(_, rev)| **rev > since_revision)
            .map(|(id, _)| id.clone())
            .chain(
                guard
                    .policy_templates
                    .values()
                    .filter(|tpl| !tpl.enabled && tpl.revision > since_revision)
                    .map(|tpl| tpl.id.clone()),
            )
            .collect();
        deleted_policy_templates.sort();
        deleted_policy_templates.dedup();

        let mut deleted_template_links: Vec<String> = guard
            .deleted_template_links
            .iter()
            .filter(|(_, rev)| **rev > since_revision)
            .map(|(id, _)| id.clone())
            .collect();
        deleted_template_links.sort();

        Ok(StoreDelta {
            authority_id,
            revision: guard.revision,
            is_full: false,
            entities,
            edges,
            policies,
            policy_templates,
            template_links,
            deleted_entities,
            deleted_edges,
            deleted_policy_templates,
            deleted_template_links,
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
            guard.policy_templates.clear();
            guard.template_links.clear();
            guard.deleted_policy_templates.clear();
            guard.deleted_template_links.clear();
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
            for tpl_id in &delta.deleted_policy_templates {
                guard.policy_templates.remove(tpl_id);
                guard.deleted_policy_templates.insert(tpl_id.clone(), rev);
                let cascaded: Vec<String> = guard
                    .template_links
                    .iter()
                    .filter(|(_, (link, _))| link.template_id == *tpl_id)
                    .map(|(id, _)| id.clone())
                    .collect();
                for link_id in cascaded {
                    guard.template_links.remove(&link_id);
                    guard.deleted_template_links.insert(link_id, rev);
                }
            }
            for link_id in &delta.deleted_template_links {
                guard.template_links.remove(link_id);
                guard.deleted_template_links.insert(link_id.clone(), rev);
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
        for tpl in &delta.policy_templates {
            guard.deleted_policy_templates.remove(&tpl.id);
            guard.policy_templates.insert(tpl.id.clone(), tpl.clone());
        }
        for link in &delta.template_links {
            guard.deleted_template_links.remove(&link.link_id);
            guard
                .template_links
                .insert(link.link_id.clone(), (link.clone(), rev));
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
