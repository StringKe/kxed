use super::RedisEntityStore;
use crate::auth::engine::store::{
    now_utc_us, validate_template_link_mutation, StoreDelta, StoredManifest, StoredPolicyTemplate,
    StoredTemplateLink,
};
use fred::prelude::{HashesInterface, KeysInterface};
use kxed_core::audit::{Actor, AuthzChangeEvent, AuthzChangeKind};
use kxed_core::auth::{AuthzError, EntityUid};

fn redis_err(op: &str, err: impl std::fmt::Display) -> AuthzError {
    AuthzError::Unavailable(format!("redis {op} failed: {err}"))
}

impl RedisEntityStore {
    pub(super) async fn list_policy_templates_impl(
        &self,
    ) -> Result<Vec<StoredPolicyTemplate>, AuthzError> {
        let entries: Vec<(String, String)> = self
            .client
            .hgetall(self.policy_templates_key())
            .await
            .map_err(|err| redis_err("hgetall policy_templates", err))?;
        let mut out: Vec<StoredPolicyTemplate> = entries
            .into_iter()
            .filter_map(|(_, raw)| serde_json::from_str::<StoredPolicyTemplate>(&raw).ok())
            .filter(|tpl| tpl.enabled)
            .collect();
        out.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(out)
    }

    pub(super) async fn put_policy_template_impl(
        &self,
        mut template: StoredPolicyTemplate,
        actor: &Actor,
        reason: &str,
    ) -> Result<u64, AuthzError> {
        if reason.trim().is_empty() || template.id.trim().is_empty() {
            return Err(AuthzError::Internal(
                "policy template id and reason must not be empty".to_owned(),
            ));
        }
        let rev: i64 = self
            .client
            .incr(self.revision_key())
            .await
            .map_err(|err| redis_err("incr revision", err))?;
        template.revision = rev.max(0) as u64;
        let encoded = serde_json::to_string(&template)
            .map_err(|err| AuthzError::Internal(format!("serialize policy template: {err}")))?;
        let _: i64 = self
            .client
            .hset(self.policy_templates_key(), (template.id.clone(), encoded))
            .await
            .map_err(|err| redis_err("hset policy_template", err))?;
        if let Ok(target) = EntityUid::new("PolicyTemplate", template.id.clone()) {
            if let Ok(event) =
                AuthzChangeEvent::new(AuthzChangeKind::PolicyPublished, actor, target, reason)
            {
                self.audit.record_change(event);
            }
        }
        Ok(template.revision)
    }

    pub(super) async fn delete_policy_template_impl(
        &self,
        template_id: &str,
        actor: &Actor,
        reason: &str,
    ) -> Result<u64, AuthzError> {
        if reason.trim().is_empty() || template_id.trim().is_empty() {
            return Err(AuthzError::Internal(
                "policy template id and reason must not be empty".to_owned(),
            ));
        }
        let _: i64 = self
            .client
            .hdel(self.policy_templates_key(), template_id)
            .await
            .map_err(|err| redis_err("hdel policy_template", err))?;
        self.cascade_delete_links_for_template(template_id).await?;
        let rev: i64 = self
            .client
            .incr(self.revision_key())
            .await
            .map_err(|err| redis_err("incr revision", err))?;
        if let Ok(target) = EntityUid::new("PolicyTemplate", template_id) {
            if let Ok(event) =
                AuthzChangeEvent::new(AuthzChangeKind::PolicyPublished, actor, target, reason)
            {
                self.audit.record_change(event);
            }
        }
        Ok(rev.max(0) as u64)
    }

    async fn cascade_delete_links_for_template(&self, template_id: &str) -> Result<(), AuthzError> {
        let entries: Vec<(String, String)> =
            self.client
                .hgetall(self.template_links_key())
                .await
                .map_err(|err| redis_err("hgetall template_links", err))?;
        for (link_id, raw) in entries {
            if let Ok(link) = serde_json::from_str::<StoredTemplateLink>(&raw) {
                if link.template_id == template_id {
                    let _: i64 = self
                        .client
                        .hdel(self.template_links_key(), link_id)
                        .await
                        .map_err(|err| redis_err("hdel template_link", err))?;
                }
            }
        }
        Ok(())
    }

    pub(super) async fn list_template_links_impl(
        &self,
        now_us: i64,
    ) -> Result<Vec<StoredTemplateLink>, AuthzError> {
        let entries: Vec<(String, String)> =
            self.client
                .hgetall(self.template_links_key())
                .await
                .map_err(|err| redis_err("hgetall template_links", err))?;
        let mut out: Vec<StoredTemplateLink> = entries
            .into_iter()
            .filter_map(|(_, raw)| serde_json::from_str::<StoredTemplateLink>(&raw).ok())
            .filter(|link| !link.is_expired(now_us))
            .collect();
        out.sort_by(|a, b| a.link_id.cmp(&b.link_id));
        Ok(out)
    }

    pub(super) async fn link_template_impl(
        &self,
        link: StoredTemplateLink,
        actor: &Actor,
        reason: &str,
    ) -> Result<u64, AuthzError> {
        validate_template_link_mutation(&link, actor, reason)?;
        let encoded = serde_json::to_string(&link)
            .map_err(|err| AuthzError::Internal(format!("serialize template link: {err}")))?;
        let _: i64 = self
            .client
            .hset(self.template_links_key(), (link.link_id.clone(), encoded))
            .await
            .map_err(|err| redis_err("hset template_link", err))?;
        let rev: i64 = self
            .client
            .incr(self.revision_key())
            .await
            .map_err(|err| redis_err("incr revision", err))?;
        let target = link
            .principal
            .clone()
            .or_else(|| link.resource.clone())
            .or_else(|| EntityUid::new("TemplateLink", link.link_id.clone()).ok());
        if let Some(uid) = target {
            if let Ok(event) =
                AuthzChangeEvent::new(AuthzChangeKind::EdgeGranted, actor, uid, reason)
            {
                self.audit.record_change(event);
            }
        }
        Ok(rev.max(0) as u64)
    }

    pub(super) async fn unlink_template_impl(
        &self,
        link_id: &str,
        actor: &Actor,
        reason: &str,
    ) -> Result<u64, AuthzError> {
        if reason.trim().is_empty() || link_id.trim().is_empty() {
            return Err(AuthzError::Internal(
                "template link id and reason must not be empty".to_owned(),
            ));
        }
        let existing_raw: Option<String> = self
            .client
            .hget(self.template_links_key(), link_id)
            .await
            .map_err(|err| redis_err("hget template_link", err))?;
        let existing = existing_raw
            .as_deref()
            .and_then(|raw| serde_json::from_str::<StoredTemplateLink>(raw).ok());
        if let Some(ref link) = existing {
            if let (Some(principal), Some(actor_id)) = (&link.principal, actor.entity_id()) {
                if actor.entity_type() == principal.entity_type() && actor_id == principal.id() {
                    return Err(AuthzError::Forbidden {
                        reason: "auth.self_role_mutation_forbidden".to_owned(),
                        decision: None,
                    });
                }
            }
        }
        let _: i64 = self
            .client
            .hdel(self.template_links_key(), link_id)
            .await
            .map_err(|err| redis_err("hdel template_link", err))?;
        let rev: i64 = self
            .client
            .incr(self.revision_key())
            .await
            .map_err(|err| redis_err("incr revision", err))?;
        let target = existing
            .as_ref()
            .and_then(|l| l.principal.clone().or_else(|| l.resource.clone()))
            .or_else(|| EntityUid::new("TemplateLink", link_id).ok());
        if let Some(uid) = target {
            if let Ok(event) =
                AuthzChangeEvent::new(AuthzChangeKind::EdgeRevoked, actor, uid, reason)
            {
                self.audit.record_change(event);
            }
        }
        Ok(rev.max(0) as u64)
    }

    pub(super) async fn put_manifest_impl(
        &self,
        mut manifest: StoredManifest,
        actor: &Actor,
        reason: &str,
    ) -> Result<u64, AuthzError> {
        if reason.trim().is_empty() || manifest.app_slug.trim().is_empty() {
            return Err(AuthzError::Internal(
                "manifest app_slug and reason must not be empty".to_owned(),
            ));
        }
        let rev: i64 = self
            .client
            .incr(self.revision_key())
            .await
            .map_err(|err| redis_err("incr revision", err))?;
        manifest.revision = rev.max(0) as u64;
        if manifest.updated_at <= 0 {
            manifest.updated_at = now_utc_us();
        }
        let encoded = serde_json::to_string(&manifest)
            .map_err(|err| AuthzError::Internal(format!("serialize manifest: {err}")))?;
        let _: i64 = self
            .client
            .hset(self.manifests_key(), (manifest.app_slug.clone(), encoded))
            .await
            .map_err(|err| redis_err("hset manifest", err))?;
        if let Ok(target) = EntityUid::new("AppAuthzManifest", manifest.app_slug.clone()) {
            if let Ok(event) =
                AuthzChangeEvent::new(AuthzChangeKind::EntityUpdated, actor, target, reason)
            {
                self.audit.record_change(event);
            }
        }
        Ok(manifest.revision)
    }

    pub(super) async fn get_manifest_impl(
        &self,
        app_slug: &str,
    ) -> Result<Option<StoredManifest>, AuthzError> {
        let raw: Option<String> = self
            .client
            .hget(self.manifests_key(), app_slug)
            .await
            .map_err(|err| redis_err("hget manifest", err))?;
        raw.as_deref()
            .map(|s| {
                serde_json::from_str::<StoredManifest>(s)
                    .map_err(|err| AuthzError::Internal(format!("decode manifest: {err}")))
            })
            .transpose()
    }

    pub(super) async fn list_manifests_impl(&self) -> Result<Vec<StoredManifest>, AuthzError> {
        let entries: Vec<(String, String)> = self
            .client
            .hgetall(self.manifests_key())
            .await
            .map_err(|err| redis_err("hgetall manifests", err))?;
        let mut out: Vec<StoredManifest> = entries
            .into_iter()
            .filter_map(|(_, raw)| serde_json::from_str::<StoredManifest>(&raw).ok())
            .collect();
        out.sort_by(|a, b| a.app_slug.cmp(&b.app_slug));
        Ok(out)
    }

    pub(super) async fn apply_templates_delta_impl(
        &self,
        delta: &StoreDelta,
        replace_full: bool,
    ) -> Result<(), AuthzError> {
        if replace_full {
            let _: i64 = self
                .client
                .del(self.policy_templates_key())
                .await
                .map_err(|err| redis_err("del policy_templates", err))?;
            let _: i64 = self
                .client
                .del(self.template_links_key())
                .await
                .map_err(|err| redis_err("del template_links", err))?;
        } else {
            for tpl_id in &delta.deleted_policy_templates {
                let _: i64 = self
                    .client
                    .hdel(self.policy_templates_key(), tpl_id)
                    .await
                    .map_err(|err| redis_err("hdel policy_template", err))?;
                self.cascade_delete_links_for_template(tpl_id).await?;
            }
            for link_id in &delta.deleted_template_links {
                let _: i64 = self
                    .client
                    .hdel(self.template_links_key(), link_id)
                    .await
                    .map_err(|err| redis_err("hdel template_link", err))?;
            }
        }
        for tpl in &delta.policy_templates {
            let encoded = serde_json::to_string(tpl)
                .map_err(|err| AuthzError::Internal(format!("serialize policy template: {err}")))?;
            let _: i64 = self
                .client
                .hset(self.policy_templates_key(), (tpl.id.clone(), encoded))
                .await
                .map_err(|err| redis_err("hset policy_template", err))?;
        }
        for link in &delta.template_links {
            let encoded = serde_json::to_string(link)
                .map_err(|err| AuthzError::Internal(format!("serialize template link: {err}")))?;
            let _: i64 = self
                .client
                .hset(self.template_links_key(), (link.link_id.clone(), encoded))
                .await
                .map_err(|err| redis_err("hset template_link", err))?;
        }
        Ok(())
    }
}
