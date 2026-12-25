use super::{
    MemoryEntityStore, StoredManifest, StoredPolicyTemplate, StoredTemplateLink, now_utc_us,
    validate_template_link_mutation,
};
use kxed_core::audit::{Actor, AuthzChangeKind};
use kxed_core::auth::{AuthzError, EntityUid};

fn require_non_empty(value: &str, field: &str) -> Result<(), AuthzError> {
    if value.trim().is_empty() {
        return Err(AuthzError::Internal(format!("{field} must not be empty")));
    }
    Ok(())
}

impl MemoryEntityStore {
    pub(super) fn list_policy_templates_sync(&self) -> Vec<StoredPolicyTemplate> {
        self.state
            .read()
            .policy_templates
            .values()
            .filter(|tpl| tpl.enabled)
            .cloned()
            .collect()
    }

    pub(super) fn put_policy_template_sync(
        &self,
        mut template: StoredPolicyTemplate,
        actor: &Actor,
        reason: &str,
    ) -> Result<u64, AuthzError> {
        require_non_empty(reason, "authorization change reason")?;
        require_non_empty(&template.id, "policy template id")?;
        let (rev, prev) = {
            let mut guard = self.state.write();
            guard.revision += 1;
            let rev = guard.revision;
            template.revision = rev;
            guard.deleted_policy_templates.remove(&template.id);
            let prev = guard
                .policy_templates
                .insert(template.id.clone(), template.clone());
            (rev, prev)
        };
        if let Ok(target) = EntityUid::new("PolicyTemplate", template.id.clone()) {
            self.record_audit(
                AuthzChangeKind::PolicyPublished,
                actor,
                target,
                reason,
                prev.and_then(|p| serde_json::to_value(p).ok()),
                serde_json::to_value(&template).ok(),
            );
        }
        crate::auth::engine::closure_cache::invalidate();
        Ok(rev)
    }

    pub(super) fn delete_policy_template_sync(
        &self,
        template_id: &str,
        actor: &Actor,
        reason: &str,
    ) -> Result<u64, AuthzError> {
        require_non_empty(reason, "authorization change reason")?;
        require_non_empty(template_id, "policy template id")?;
        let (rev, prev) = {
            let mut guard = self.state.write();
            guard.revision += 1;
            let rev = guard.revision;
            let prev = guard.policy_templates.remove(template_id);
            guard
                .deleted_policy_templates
                .insert(template_id.to_owned(), rev);
            let removed_links: Vec<String> = guard
                .template_links
                .iter()
                .filter(|(_, (link, _))| link.template_id == template_id)
                .map(|(id, _)| id.clone())
                .collect();
            for link_id in removed_links {
                guard.template_links.remove(&link_id);
                guard.deleted_template_links.insert(link_id, rev);
            }
            (rev, prev)
        };
        if let Ok(target) = EntityUid::new("PolicyTemplate", template_id) {
            self.record_audit(
                AuthzChangeKind::PolicyPublished,
                actor,
                target,
                reason,
                prev.and_then(|p| serde_json::to_value(p).ok()),
                None,
            );
        }
        crate::auth::engine::closure_cache::invalidate();
        Ok(rev)
    }

    pub(super) fn list_template_links_sync(&self, now_us: i64) -> Vec<StoredTemplateLink> {
        self.state
            .read()
            .template_links
            .values()
            .filter(|(link, _)| !link.is_expired(now_us))
            .map(|(link, _)| link.clone())
            .collect()
    }

    pub(super) fn link_template_sync(
        &self,
        link: StoredTemplateLink,
        actor: &Actor,
        reason: &str,
    ) -> Result<u64, AuthzError> {
        validate_template_link_mutation(&link, actor, reason)?;
        let (rev, prev) = {
            let mut guard = self.state.write();
            guard.revision += 1;
            let rev = guard.revision;
            guard.deleted_template_links.remove(&link.link_id);
            let prev = guard
                .template_links
                .insert(link.link_id.clone(), (link.clone(), rev))
                .map(|(old, _)| old);
            (rev, prev)
        };
        let target = link
            .principal
            .clone()
            .or_else(|| link.resource.clone())
            .or_else(|| EntityUid::new("TemplateLink", link.link_id.clone()).ok());
        if let Some(target) = target {
            self.record_audit(
                AuthzChangeKind::EdgeGranted,
                actor,
                target,
                reason,
                prev.and_then(|p| serde_json::to_value(p).ok()),
                serde_json::to_value(&link).ok(),
            );
        }
        crate::auth::engine::closure_cache::invalidate();
        Ok(rev)
    }

    pub(super) fn unlink_template_sync(
        &self,
        link_id: &str,
        actor: &Actor,
        reason: &str,
    ) -> Result<u64, AuthzError> {
        require_non_empty(reason, "authorization change reason")?;
        require_non_empty(link_id, "template link id")?;
        let (rev, prev) = {
            let mut guard = self.state.write();
            if let Some((existing, _)) = guard.template_links.get(link_id) {
                if let (Some(principal), Some(actor_id)) = (&existing.principal, actor.entity_id())
                {
                    if actor.entity_type() == principal.entity_type() && actor_id == principal.id()
                    {
                        return Err(AuthzError::Forbidden {
                            reason: "auth.self_role_mutation_forbidden".to_owned(),
                            decision: None,
                        });
                    }
                }
            }
            guard.revision += 1;
            let rev = guard.revision;
            let prev = guard.template_links.remove(link_id).map(|(old, _)| old);
            if prev.is_some() {
                guard.deleted_template_links.insert(link_id.to_owned(), rev);
            }
            (rev, prev)
        };
        let target = prev
            .as_ref()
            .and_then(|p| p.principal.clone().or_else(|| p.resource.clone()))
            .or_else(|| EntityUid::new("TemplateLink", link_id).ok());
        if let Some(target) = target {
            self.record_audit(
                AuthzChangeKind::EdgeRevoked,
                actor,
                target,
                reason,
                prev.and_then(|p| serde_json::to_value(p).ok()),
                None,
            );
        }
        crate::auth::engine::closure_cache::invalidate();
        Ok(rev)
    }

    pub(super) fn put_manifest_sync(
        &self,
        mut manifest: StoredManifest,
        actor: &Actor,
        reason: &str,
    ) -> Result<u64, AuthzError> {
        require_non_empty(reason, "authorization change reason")?;
        require_non_empty(&manifest.app_slug, "manifest app_slug")?;
        let (rev, prev) = {
            let mut guard = self.state.write();
            guard.revision += 1;
            let rev = guard.revision;
            manifest.revision = rev;
            if manifest.updated_at <= 0 {
                manifest.updated_at = now_utc_us();
            }
            let prev = guard
                .manifests
                .insert(manifest.app_slug.clone(), manifest.clone());
            (rev, prev)
        };
        if let Ok(target) = EntityUid::new("AppAuthzManifest", manifest.app_slug.clone()) {
            self.record_audit(
                AuthzChangeKind::EntityUpdated,
                actor,
                target,
                reason,
                prev.map(|p| {
                    serde_json::json!({
                        "app_slug": p.app_slug,
                        "build_version": p.build_version,
                        "digest": p.digest,
                    })
                }),
                Some(serde_json::json!({
                    "app_slug": manifest.app_slug,
                    "build_version": manifest.build_version,
                    "digest": manifest.digest,
                })),
            );
        }
        Ok(rev)
    }

    pub(super) fn get_manifest_sync(&self, app_slug: &str) -> Option<StoredManifest> {
        self.state.read().manifests.get(app_slug).cloned()
    }

    pub(super) fn list_manifests_sync(&self) -> Vec<StoredManifest> {
        self.state.read().manifests.values().cloned().collect()
    }
}
