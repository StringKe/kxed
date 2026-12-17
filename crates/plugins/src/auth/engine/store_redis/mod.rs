//! Redis `EntityStore` 后端（基于 `fred` 客户端，支持多实例共享实体与策略快照）。

mod crud;
mod delta;
mod manifests_templates;
mod queries;

use crate::auth::engine::audit::{AuthzAuditSink, TracingAuthzAuditSink};
use crate::auth::engine::store::{
    EntityStore, StoreDelta, StoredEdge, StoredEntity, StoredManifest, StoredPolicy,
    StoredPolicyTemplate, StoredTemplateLink,
};
use fred::prelude::Client as RedisClient;
use kxed_core::audit::Actor;
use kxed_core::auth::{AuthzError, BoxFuture, EntityUid};
use std::sync::Arc;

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
    fn load_closure<'a>(
        &'a self,
        roots: &'a [EntityUid],
        now_us: i64,
    ) -> BoxFuture<'a, Result<Vec<StoredEntity>, AuthzError>> {
        Box::pin(self.load_closure_impl(roots, now_us))
    }

    fn upsert_entity<'a>(
        &'a self,
        entity: StoredEntity,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), AuthzError>> {
        Box::pin(async move {
            self.upsert_entity_impl(entity, actor, reason).await?;
            crate::auth::engine::closure_cache::invalidate();
            Ok(())
        })
    }

    fn delete_entity<'a>(
        &'a self,
        uid: &'a EntityUid,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), AuthzError>> {
        Box::pin(async move {
            self.delete_entity_impl(uid, actor, reason).await?;
            crate::auth::engine::closure_cache::invalidate();
            Ok(())
        })
    }

    fn grant_edge<'a>(
        &'a self,
        edge: StoredEdge,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), AuthzError>> {
        Box::pin(async move {
            self.grant_edge_impl(edge, actor, reason).await?;
            crate::auth::engine::closure_cache::invalidate();
            Ok(())
        })
    }

    fn revoke_edge<'a>(
        &'a self,
        child: &'a EntityUid,
        parent: &'a EntityUid,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), AuthzError>> {
        Box::pin(async move {
            self.revoke_edge_impl(child, parent, actor, reason).await?;
            crate::auth::engine::closure_cache::invalidate();
            Ok(())
        })
    }

    fn list_policies<'a>(&'a self) -> BoxFuture<'a, Result<Vec<StoredPolicy>, AuthzError>> {
        Box::pin(self.list_policies_impl())
    }

    fn put_policy<'a>(
        &'a self,
        policy: StoredPolicy,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<u64, AuthzError>> {
        Box::pin(async move {
            let rev = self.put_policy_impl(policy, actor, reason).await?;
            crate::auth::engine::closure_cache::invalidate();
            Ok(rev)
        })
    }

    fn list_policy_templates<'a>(
        &'a self,
    ) -> BoxFuture<'a, Result<Vec<StoredPolicyTemplate>, AuthzError>> {
        Box::pin(self.list_policy_templates_impl())
    }

    fn put_policy_template<'a>(
        &'a self,
        template: StoredPolicyTemplate,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<u64, AuthzError>> {
        Box::pin(async move {
            let rev = self
                .put_policy_template_impl(template, actor, reason)
                .await?;
            crate::auth::engine::closure_cache::invalidate();
            Ok(rev)
        })
    }

    fn delete_policy_template<'a>(
        &'a self,
        template_id: &'a str,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<u64, AuthzError>> {
        Box::pin(async move {
            let rev = self
                .delete_policy_template_impl(template_id, actor, reason)
                .await?;
            crate::auth::engine::closure_cache::invalidate();
            Ok(rev)
        })
    }

    fn list_template_links<'a>(
        &'a self,
        now_us: i64,
    ) -> BoxFuture<'a, Result<Vec<StoredTemplateLink>, AuthzError>> {
        Box::pin(self.list_template_links_impl(now_us))
    }

    fn link_template<'a>(
        &'a self,
        link: StoredTemplateLink,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<u64, AuthzError>> {
        Box::pin(async move {
            let rev = self.link_template_impl(link, actor, reason).await?;
            crate::auth::engine::closure_cache::invalidate();
            Ok(rev)
        })
    }

    fn unlink_template<'a>(
        &'a self,
        link_id: &'a str,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<u64, AuthzError>> {
        Box::pin(async move {
            let rev = self.unlink_template_impl(link_id, actor, reason).await?;
            crate::auth::engine::closure_cache::invalidate();
            Ok(rev)
        })
    }

    fn put_manifest<'a>(
        &'a self,
        manifest: StoredManifest,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<u64, AuthzError>> {
        Box::pin(self.put_manifest_impl(manifest, actor, reason))
    }

    fn get_manifest<'a>(
        &'a self,
        app_slug: &'a str,
    ) -> BoxFuture<'a, Result<Option<StoredManifest>, AuthzError>> {
        Box::pin(self.get_manifest_impl(app_slug))
    }

    fn list_manifests<'a>(&'a self) -> BoxFuture<'a, Result<Vec<StoredManifest>, AuthzError>> {
        Box::pin(self.list_manifests_impl())
    }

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

    fn list_entities_by_type<'a>(
        &'a self,
        entity_type: &'a str,
    ) -> BoxFuture<'a, Result<Vec<StoredEntity>, AuthzError>> {
        Box::pin(self.list_entities_by_type_impl(entity_type))
    }

    fn list_edges_by_child<'a>(
        &'a self,
        child: &'a EntityUid,
        now_us: i64,
    ) -> BoxFuture<'a, Result<Vec<StoredEdge>, AuthzError>> {
        Box::pin(self.list_edges_by_child_impl(child, now_us))
    }

    fn list_edges_by_parent<'a>(
        &'a self,
        parent: &'a EntityUid,
        now_us: i64,
    ) -> BoxFuture<'a, Result<Vec<StoredEdge>, AuthzError>> {
        Box::pin(self.list_edges_by_parent_impl(parent, now_us))
    }

    fn export_delta<'a>(
        &'a self,
        since_revision: u64,
        now_us: i64,
    ) -> BoxFuture<'a, Result<StoreDelta, AuthzError>> {
        Box::pin(self.export_delta_impl(since_revision, now_us))
    }

    fn apply_delta<'a>(&'a self, delta: &'a StoreDelta) -> BoxFuture<'a, Result<(), AuthzError>> {
        Box::pin(async move {
            self.apply_delta_impl(delta).await?;
            crate::auth::engine::closure_cache::invalidate();
            Ok(())
        })
    }
}
