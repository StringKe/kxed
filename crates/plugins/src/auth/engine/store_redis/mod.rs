//! Redis `EntityStore` 后端（基于 `fred` 客户端，支持单机、主备、Sentinel 与 Cluster 四类拓扑）。

mod crud;
mod delta;
mod manifests_templates;
mod queries;
mod records;
#[cfg(test)]
mod tests;

use crate::auth::engine::audit::{AuthzAuditSink, TracingAuthzAuditSink};
use crate::auth::engine::store::{
    EntityStore, StoreDelta, StoredEdge, StoredEntity, StoredManifest, StoredPolicy,
    StoredPolicyTemplate, StoredTemplateLink,
};
use crate::auth::engine::store_methods::{invalidate_after, shared_entity_methods};
use crate::auth::stateful::store::redis_ops::del_keys_batch;
use crate::redis::escape_hash_tag;
use fred::prelude::{Client as RedisClient, KeysInterface};
use kxed_core::audit::Actor;
use kxed_core::auth::{AuthzError, BoxFuture, EntityUid};
use std::sync::Arc;

fn redis_err(op: &str, err: impl std::fmt::Display) -> AuthzError {
    AuthzError::Unavailable(format!("redis {op} failed: {err}"))
}

fn validate_reason(reason: &str) -> Result<(), AuthzError> {
    if reason.trim().is_empty() {
        return Err(AuthzError::Internal(
            "authorization change requires a non-empty reason".to_owned(),
        ));
    }
    Ok(())
}

pub(super) fn store_key(prefix: &str, suffix: &str) -> String {
    let safe = escape_hash_tag(prefix);
    format!("{safe}:authz:{{store:{safe}}}:{suffix}")
}

pub(super) fn entity_edge_key(prefix: &str, uid: &EntityUid, suffix: &str) -> String {
    let safe_prefix = escape_hash_tag(prefix);
    let safe_uid = escape_hash_tag(&uid.to_string());
    format!("{safe_prefix}:authz:{{ent:{safe_uid}}}:{suffix}")
}

/// 基于 Redis Hash/Key 的 `EntityStore` 后端：store 级元数据共用 `{store:<prefix>}` 槽位，实体邻接边按 `{ent:<uid>}` 分片。
pub struct RedisEntityStore {
    pub(super) client: RedisClient,
    prefix: String,
    pub(super) audit: Arc<dyn AuthzAuditSink>,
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

    async fn bump_revision(&self) -> Result<u64, AuthzError> {
        let rev: i64 = self
            .client
            .incr(self.revision_key())
            .await
            .map_err(|err| redis_err("incr revision", err))?;
        Ok(rev.max(0) as u64)
    }

    pub(super) async fn del_keys(
        &self,
        keys: &[String],
        operation: &'static str,
    ) -> Result<(), AuthzError> {
        let _ = del_keys_batch(&self.client, keys)
            .await
            .map_err(|err| redis_err(operation, err))?;
        Ok(())
    }

    pub(super) fn entities_key(&self) -> String {
        store_key(&self.prefix, "entities")
    }

    pub(super) fn edges_key(&self, child: &EntityUid) -> String {
        entity_edge_key(&self.prefix, child, "edges")
    }

    pub(super) fn parent_edges_key(&self, parent: &EntityUid) -> String {
        entity_edge_key(&self.prefix, parent, "parent_edges")
    }

    pub(super) fn all_edges_key(&self) -> String {
        store_key(&self.prefix, "all_edges")
    }

    pub(super) fn edge_field(child: &EntityUid, parent: &EntityUid) -> String {
        format!("{child}\0{parent}")
    }

    pub(super) fn policies_key(&self) -> String {
        store_key(&self.prefix, "policies")
    }

    pub(super) fn policy_templates_key(&self) -> String {
        store_key(&self.prefix, "policy_templates")
    }

    pub(super) fn template_links_key(&self) -> String {
        store_key(&self.prefix, "template_links")
    }

    pub(super) fn manifests_key(&self) -> String {
        store_key(&self.prefix, "manifests")
    }

    pub(super) fn revision_key(&self) -> String {
        store_key(&self.prefix, "revision")
    }

    pub(super) fn authoritative_revision_key(&self) -> String {
        store_key(&self.prefix, "authoritative_revision")
    }

    pub(super) fn self_authority_id_key(&self) -> String {
        store_key(&self.prefix, "authority_id")
    }

    pub(super) fn authoritative_authority_id_key(&self) -> String {
        store_key(&self.prefix, "authoritative_authority_id")
    }
}

impl EntityStore for RedisEntityStore {
    shared_entity_methods!();

    fn current_revision<'a>(&'a self) -> BoxFuture<'a, Result<u64, AuthzError>> {
        Box::pin(self.current_revision_impl())
    }

    fn authoritative_revision<'a>(&'a self) -> BoxFuture<'a, Result<u64, AuthzError>> {
        Box::pin(self.authoritative_revision_impl())
    }

    fn authority_id<'a>(&'a self) -> BoxFuture<'a, Result<Option<String>, AuthzError>> {
        Box::pin(async move { self.authority_id_impl().await.map(Some) })
    }

    fn authoritative_state<'a>(
        &'a self,
    ) -> BoxFuture<'a, Result<(Option<String>, u64), AuthzError>> {
        Box::pin(self.authoritative_state_impl())
    }
}
