//! Redis `EntityStore` 后端（基于 `fred` 客户端，支持多实例共享实体与策略快照）。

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

/// 基于 Redis Hash/Key 的 `EntityStore` 后端。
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

    pub(super) fn entities_key(&self) -> String {
        format!("{}:authz:entities", self.prefix)
    }

    pub(super) fn edges_key(&self, child: &EntityUid) -> String {
        format!("{}:authz:edges:{child}", self.prefix)
    }

    pub(super) fn parent_edges_key(&self, parent: &EntityUid) -> String {
        format!("{}:authz:parent_edges:{parent}", self.prefix)
    }

    pub(super) fn all_edges_key(&self) -> String {
        format!("{}:authz:all_edges", self.prefix)
    }

    pub(super) fn edge_field(child: &EntityUid, parent: &EntityUid) -> String {
        format!("{child}\0{parent}")
    }

    pub(super) fn policies_key(&self) -> String {
        format!("{}:authz:policies", self.prefix)
    }

    pub(super) fn policy_templates_key(&self) -> String {
        format!("{}:authz:policy_templates", self.prefix)
    }

    pub(super) fn template_links_key(&self) -> String {
        format!("{}:authz:template_links", self.prefix)
    }

    pub(super) fn manifests_key(&self) -> String {
        format!("{}:authz:manifests", self.prefix)
    }

    pub(super) fn revision_key(&self) -> String {
        format!("{}:authz:revision", self.prefix)
    }

    pub(super) fn authoritative_revision_key(&self) -> String {
        format!("{}:authz:authoritative_revision", self.prefix)
    }

    pub(super) fn self_authority_id_key(&self) -> String {
        format!("{}:authz:authority_id", self.prefix)
    }

    pub(super) fn authoritative_authority_id_key(&self) -> String {
        format!("{}:authz:authoritative_authority_id", self.prefix)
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
