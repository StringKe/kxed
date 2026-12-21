use super::{redis_err, validate_reason, RedisEntityStore};
use crate::auth::engine::store::{
    generate_authority_id, normalize_authority_id, StoredEdge, StoredEntity, StoredPolicy,
};
use crate::auth::stateful::store::redis_ops::mget_values;
use fred::prelude::KeysInterface;
use fred::types::SetOptions;
use kxed_core::audit::{Actor, AuthzChangeEvent, AuthzChangeKind};
use kxed_core::auth::{AuthzError, EntityUid};

impl RedisEntityStore {
    pub(super) async fn list_policies_impl(&self) -> Result<Vec<StoredPolicy>, AuthzError> {
        Ok(self
            .read_records::<StoredPolicy>(self.policies_key(), "hgetall policies")
            .await?
            .filter(|policy| policy.enabled)
            .collect())
    }

    pub(super) async fn put_policy_impl(
        &self,
        mut policy: StoredPolicy,
        actor: &Actor,
        reason: &str,
    ) -> Result<u64, AuthzError> {
        validate_reason(reason)?;
        policy.revision = self.bump_revision().await?;
        self.write_policy(&policy).await?;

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
        let rev: Option<i64> = self
            .client
            .get(self.revision_key())
            .await
            .map_err(|err| redis_err("get revision", err))?;
        Ok(rev.unwrap_or(0).max(0) as u64)
    }

    pub(super) async fn authoritative_revision_impl(&self) -> Result<u64, AuthzError> {
        let rev: Option<i64> = self
            .client
            .get(self.authoritative_revision_key())
            .await
            .map_err(|err| redis_err("get authoritative_revision", err))?;
        Ok(rev.unwrap_or(0).max(0) as u64)
    }

    pub(super) async fn authority_id_impl(&self) -> Result<String, AuthzError> {
        let key = self.self_authority_id_key();
        let existing: Option<String> = self
            .client
            .get(&key)
            .await
            .map_err(|err| redis_err("get authority_id", err))?;
        if let Some(id) = normalize_authority_id(existing.as_deref()) {
            return Ok(id.to_owned());
        }
        let candidate = generate_authority_id()?;
        let _: Option<String> = self
            .client
            .set(&key, candidate.as_str(), None, Some(SetOptions::NX), false)
            .await
            .map_err(|err| redis_err("set authority_id", err))?;
        let persisted: Option<String> = self
            .client
            .get(&key)
            .await
            .map_err(|err| redis_err("readback authority_id", err))?;
        normalize_authority_id(persisted.as_deref())
            .map(str::to_owned)
            .ok_or_else(|| {
                AuthzError::Unavailable("redis authority_id missing after SET NX".to_owned())
            })
    }

    pub(super) async fn authoritative_state_impl(
        &self,
    ) -> Result<(Option<String>, u64), AuthzError> {
        let keys = [
            self.authoritative_revision_key(),
            self.authoritative_authority_id_key(),
        ];
        let mut vals: Vec<Option<String>> = mget_values(&self.client, &keys)
            .await
            .map_err(|err| redis_err("mget authoritative_state", err))?;
        let raw_auth = vals.pop().flatten();
        let raw_rev = vals.pop().flatten();
        let rev = raw_rev
            .as_deref()
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(0)
            .max(0) as u64;
        Ok((
            normalize_authority_id(raw_auth.as_deref()).map(str::to_owned),
            rev,
        ))
    }

    pub(super) async fn list_entities_by_type_impl(
        &self,
        entity_type: &str,
    ) -> Result<Vec<StoredEntity>, AuthzError> {
        let mut out: Vec<_> = self
            .read_records::<StoredEntity>(self.entities_key(), "hgetall entities")
            .await?
            .filter(|entity| entity.uid.entity_type() == entity_type)
            .collect();
        out.sort_by(|a, b| a.uid.cmp(&b.uid));
        Ok(out)
    }

    pub(super) async fn list_edges_by_child_impl(
        &self,
        child: &EntityUid,
        now_us: i64,
    ) -> Result<Vec<StoredEdge>, AuthzError> {
        let mut out: Vec<_> = self
            .read_records::<StoredEdge>(self.edges_key(child), "hgetall child edges")
            .await?
            .filter(|edge| !edge.is_expired(now_us))
            .collect();
        out.sort_by(|a, b| a.parent.cmp(&b.parent));
        Ok(out)
    }

    pub(super) async fn list_edges_by_parent_impl(
        &self,
        parent: &EntityUid,
        now_us: i64,
    ) -> Result<Vec<StoredEdge>, AuthzError> {
        let mut out: Vec<_> = self
            .read_records::<StoredEdge>(self.parent_edges_key(parent), "hgetall parent edges")
            .await?
            .filter(|edge| !edge.is_expired(now_us))
            .collect();
        out.sort_by(|a, b| a.child.cmp(&b.child));
        Ok(out)
    }
}
