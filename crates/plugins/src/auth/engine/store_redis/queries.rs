use super::RedisEntityStore;
use crate::auth::engine::store::{
    generate_authority_id, normalize_authority_id, StoredEdge, StoredEntity, StoredPolicy,
};
use fred::prelude::{HashesInterface, KeysInterface};
use fred::types::SetOptions;
use kxed_core::audit::{Actor, AuthzChangeEvent, AuthzChangeKind};
use kxed_core::auth::{AuthzError, EntityUid};

impl RedisEntityStore {
    pub(super) async fn list_policies_impl(&self) -> Result<Vec<StoredPolicy>, AuthzError> {
        let entries: Vec<(String, String)> = self
            .client
            .hgetall(self.policies_key())
            .await
            .map_err(|err| {
                AuthzError::Unavailable(format!("redis hgetall policies failed: {err}"))
            })?;
        let mut out = Vec::new();
        for (_, raw) in entries {
            if let Ok(policy) = serde_json::from_str::<StoredPolicy>(&raw) {
                if policy.enabled {
                    out.push(policy);
                }
            }
        }
        Ok(out)
    }

    pub(super) async fn put_policy_impl(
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
        let rev: i64 =
            self.client.incr(self.revision_key()).await.map_err(|err| {
                AuthzError::Unavailable(format!("redis incr revision failed: {err}"))
            })?;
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
    }

    pub(super) async fn current_revision_impl(&self) -> Result<u64, AuthzError> {
        let rev: Option<i64> =
            self.client.get(self.revision_key()).await.map_err(|err| {
                AuthzError::Unavailable(format!("redis get revision failed: {err}"))
            })?;
        Ok(rev.unwrap_or(0).max(0) as u64)
    }

    pub(super) async fn authoritative_revision_impl(&self) -> Result<u64, AuthzError> {
        let rev: Option<i64> = self
            .client
            .get(self.authoritative_revision_key())
            .await
            .map_err(|err| {
                AuthzError::Unavailable(format!("redis get authoritative_revision failed: {err}"))
            })?;
        Ok(rev.unwrap_or(0).max(0) as u64)
    }

    pub(super) async fn authority_id_impl(&self) -> Result<String, AuthzError> {
        let key = self.self_authority_id_key();
        let existing: Option<String> = self.client.get(&key).await.map_err(|err| {
            AuthzError::Unavailable(format!("redis get authority_id failed: {err}"))
        })?;
        if let Some(id) = normalize_authority_id(existing.as_deref()) {
            return Ok(id.to_owned());
        }
        let candidate = generate_authority_id()?;
        let _: Option<String> = self
            .client
            .set(&key, candidate.as_str(), None, Some(SetOptions::NX), false)
            .await
            .map_err(|err| {
                AuthzError::Unavailable(format!("redis set authority_id failed: {err}"))
            })?;
        let persisted: Option<String> = self.client.get(&key).await.map_err(|err| {
            AuthzError::Unavailable(format!("redis readback authority_id failed: {err}"))
        })?;
        normalize_authority_id(persisted.as_deref())
            .map(str::to_owned)
            .ok_or_else(|| {
                AuthzError::Unavailable("redis authority_id missing after SET NX".to_owned())
            })
    }

    pub(super) async fn authoritative_state_impl(
        &self,
    ) -> Result<(Option<String>, u64), AuthzError> {
        let rev = self.authoritative_revision_impl().await?;
        let raw: Option<String> = self
            .client
            .get(self.authoritative_authority_id_key())
            .await
            .map_err(|err| {
                AuthzError::Unavailable(format!(
                    "redis get authoritative_authority_id failed: {err}"
                ))
            })?;
        Ok((
            normalize_authority_id(raw.as_deref()).map(str::to_owned),
            rev,
        ))
    }

    pub(super) async fn list_entities_by_type_impl(
        &self,
        entity_type: &str,
    ) -> Result<Vec<StoredEntity>, AuthzError> {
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
    }

    pub(super) async fn list_edges_by_child_impl(
        &self,
        child: &EntityUid,
        now_us: i64,
    ) -> Result<Vec<StoredEdge>, AuthzError> {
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
    }

    pub(super) async fn list_edges_by_parent_impl(
        &self,
        parent: &EntityUid,
        now_us: i64,
    ) -> Result<Vec<StoredEdge>, AuthzError> {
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
    }
}
