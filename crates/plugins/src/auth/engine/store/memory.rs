use super::{
    now_utc_us, EntityStore, StoreDelta, StoredEdge, StoredEntity, StoredManifest, StoredPolicy,
    StoredPolicyTemplate, StoredTemplateLink,
};
use crate::auth::engine::audit::{AuthzAuditSink, TracingAuthzAuditSink};
use kxed_core::audit::Actor;
use kxed_core::auth::{AuthzError, BoxFuture, EntityUid};
use parking_lot::RwLock;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

#[derive(Default)]
pub(super) struct MemoryState {
    pub(super) entities: HashMap<EntityUid, (StoredEntity, u64)>,
    pub(super) entity_created_at: HashMap<EntityUid, i64>,
    pub(super) edges: HashMap<(EntityUid, EntityUid), (StoredEdge, u64)>,
    pub(super) edges_by_child: HashMap<EntityUid, HashMap<EntityUid, Option<i64>>>,
    pub(super) edges_by_parent: HashMap<EntityUid, HashSet<EntityUid>>,
    pub(super) policies: BTreeMap<String, StoredPolicy>,
    pub(super) policy_templates: BTreeMap<String, StoredPolicyTemplate>,
    pub(super) template_links: BTreeMap<String, (StoredTemplateLink, u64)>,
    pub(super) manifests: BTreeMap<String, StoredManifest>,
    pub(super) deleted_entities: HashMap<EntityUid, u64>,
    pub(super) deleted_edges: HashMap<(EntityUid, EntityUid), u64>,
    pub(super) deleted_policy_templates: HashMap<String, u64>,
    pub(super) deleted_template_links: HashMap<String, u64>,
    pub(super) revision: u64,
    pub(super) authoritative_revision: u64,
    pub(super) self_authority_id: Option<String>,
    pub(super) synced_authority_id: Option<String>,
}

/// 单机原生内存 `EntityStore`，线程安全、零外部依赖，适合测试与轻量部署。
pub struct MemoryEntityStore {
    pub(super) state: RwLock<MemoryState>,
    pub(super) audit: Arc<dyn AuthzAuditSink>,
}

impl Default for MemoryEntityStore {
    fn default() -> Self {
        Self::new()
    }
}

impl MemoryEntityStore {
    pub fn new() -> Self {
        Self {
            state: RwLock::new(MemoryState::default()),
            audit: Arc::new(TracingAuthzAuditSink),
        }
    }

    pub fn with_audit_sink(mut self, audit: Arc<dyn AuthzAuditSink>) -> Self {
        self.audit = audit;
        self
    }

    /// 便捷同步插入实体（供单机初始化与测试夹具使用，不走异步）。
    pub fn insert_entity_sync(&self, entity: StoredEntity) {
        let mut guard = self.state.write();
        guard.revision += 1;
        let rev = guard.revision;
        let now = now_utc_us();
        guard.deleted_entities.remove(&entity.uid);
        let prev = guard
            .entities
            .insert(entity.uid.clone(), (entity.clone(), rev));
        if prev.is_none() {
            guard.entity_created_at.insert(entity.uid, now);
        }
        crate::auth::engine::closure_cache::invalidate();
    }

    /// 便捷同步插入边（供测试夹具使用）。
    pub fn insert_edge_sync(&self, edge: StoredEdge) {
        let mut guard = self.state.write();
        guard.revision += 1;
        let rev = guard.revision;
        guard.upsert_edge_entry(edge, rev);
        crate::auth::engine::closure_cache::invalidate();
    }
}

impl EntityStore for MemoryEntityStore {
    fn load_closure<'a>(
        &'a self,
        roots: &'a [EntityUid],
        now_us: i64,
    ) -> BoxFuture<'a, Result<Vec<StoredEntity>, AuthzError>> {
        Box::pin(async move { Ok(self.load_closure_sync(roots, now_us)) })
    }

    fn upsert_entity<'a>(
        &'a self,
        entity: StoredEntity,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), AuthzError>> {
        Box::pin(async move { self.upsert_entity_sync(entity, actor, reason) })
    }

    fn delete_entity<'a>(
        &'a self,
        uid: &'a EntityUid,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), AuthzError>> {
        Box::pin(async move { self.delete_entity_sync(uid, actor, reason) })
    }

    fn grant_edge<'a>(
        &'a self,
        edge: StoredEdge,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), AuthzError>> {
        Box::pin(async move { self.grant_edge_sync(edge, actor, reason) })
    }

    fn revoke_edge<'a>(
        &'a self,
        child: &'a EntityUid,
        parent: &'a EntityUid,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), AuthzError>> {
        Box::pin(async move { self.revoke_edge_sync(child, parent, actor, reason) })
    }

    fn list_policies<'a>(&'a self) -> BoxFuture<'a, Result<Vec<StoredPolicy>, AuthzError>> {
        Box::pin(async move { Ok(self.list_policies_sync()) })
    }

    fn put_policy<'a>(
        &'a self,
        policy: StoredPolicy,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<u64, AuthzError>> {
        Box::pin(async move {
            let rev = self.put_policy_sync(policy, actor, reason)?;
            crate::auth::engine::closure_cache::invalidate();
            Ok(rev)
        })
    }

    fn list_policy_templates<'a>(
        &'a self,
    ) -> BoxFuture<'a, Result<Vec<StoredPolicyTemplate>, AuthzError>> {
        Box::pin(async move { Ok(self.list_policy_templates_sync()) })
    }

    fn put_policy_template<'a>(
        &'a self,
        template: StoredPolicyTemplate,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<u64, AuthzError>> {
        Box::pin(async move { self.put_policy_template_sync(template, actor, reason) })
    }

    fn delete_policy_template<'a>(
        &'a self,
        template_id: &'a str,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<u64, AuthzError>> {
        Box::pin(async move { self.delete_policy_template_sync(template_id, actor, reason) })
    }

    fn list_template_links<'a>(
        &'a self,
        now_us: i64,
    ) -> BoxFuture<'a, Result<Vec<StoredTemplateLink>, AuthzError>> {
        Box::pin(async move { Ok(self.list_template_links_sync(now_us)) })
    }

    fn link_template<'a>(
        &'a self,
        link: StoredTemplateLink,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<u64, AuthzError>> {
        Box::pin(async move { self.link_template_sync(link, actor, reason) })
    }

    fn unlink_template<'a>(
        &'a self,
        link_id: &'a str,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<u64, AuthzError>> {
        Box::pin(async move { self.unlink_template_sync(link_id, actor, reason) })
    }

    fn put_manifest<'a>(
        &'a self,
        manifest: StoredManifest,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<u64, AuthzError>> {
        Box::pin(async move { self.put_manifest_sync(manifest, actor, reason) })
    }

    fn get_manifest<'a>(
        &'a self,
        app_slug: &'a str,
    ) -> BoxFuture<'a, Result<Option<StoredManifest>, AuthzError>> {
        Box::pin(async move { Ok(self.get_manifest_sync(app_slug)) })
    }

    fn list_manifests<'a>(&'a self) -> BoxFuture<'a, Result<Vec<StoredManifest>, AuthzError>> {
        Box::pin(async move { Ok(self.list_manifests_sync()) })
    }

    fn current_revision<'a>(&'a self) -> BoxFuture<'a, Result<u64, AuthzError>> {
        Box::pin(async move { Ok(self.state.read().revision) })
    }

    fn authoritative_revision<'a>(&'a self) -> BoxFuture<'a, Result<u64, AuthzError>> {
        Box::pin(async move { Ok(self.state.read().authoritative_revision) })
    }

    fn authority_id<'a>(&'a self) -> BoxFuture<'a, Result<Option<String>, AuthzError>> {
        Box::pin(async move { self.authority_id_sync().map(Some) })
    }

    fn authoritative_state<'a>(
        &'a self,
    ) -> BoxFuture<'a, Result<(Option<String>, u64), AuthzError>> {
        Box::pin(async move {
            let guard = self.state.read();
            Ok((
                guard.synced_authority_id.clone(),
                guard.authoritative_revision,
            ))
        })
    }

    fn list_entities_by_type<'a>(
        &'a self,
        entity_type: &'a str,
    ) -> BoxFuture<'a, Result<Vec<StoredEntity>, AuthzError>> {
        Box::pin(async move { Ok(self.list_entities_by_type_sync(entity_type)) })
    }

    fn list_edges_by_child<'a>(
        &'a self,
        child: &'a EntityUid,
        now_us: i64,
    ) -> BoxFuture<'a, Result<Vec<StoredEdge>, AuthzError>> {
        Box::pin(async move { Ok(self.list_edges_by_child_sync(child, now_us)) })
    }

    fn list_edges_by_parent<'a>(
        &'a self,
        parent: &'a EntityUid,
        now_us: i64,
    ) -> BoxFuture<'a, Result<Vec<StoredEdge>, AuthzError>> {
        Box::pin(async move { Ok(self.list_edges_by_parent_sync(parent, now_us)) })
    }

    fn list_edges_by_children<'a>(
        &'a self,
        children: &'a [EntityUid],
        now_us: i64,
    ) -> BoxFuture<'a, Result<HashMap<EntityUid, Vec<StoredEdge>>, AuthzError>> {
        Box::pin(async move { Ok(self.list_edges_by_children_sync(children, now_us)) })
    }

    fn list_entity_created_at_by_type<'a>(
        &'a self,
        entity_type: &'a str,
    ) -> BoxFuture<'a, Result<HashMap<String, i64>, AuthzError>> {
        Box::pin(async move { Ok(self.list_entity_created_at_by_type_sync(entity_type)) })
    }

    fn paginate_entity_ids_by_created_at<'a>(
        &'a self,
        entity_type: &'a str,
        descending: bool,
        limit: u64,
        offset: u64,
    ) -> BoxFuture<'a, Result<(Vec<String>, u64), AuthzError>> {
        Box::pin(async move {
            Ok(self.paginate_entity_ids_by_created_at_sync(entity_type, descending, limit, offset))
        })
    }

    fn create_entity_unique<'a>(
        &'a self,
        entity: StoredEntity,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), AuthzError>> {
        Box::pin(async move { self.create_entity_unique_sync(entity, actor, reason) })
    }

    fn upsert_entities_atomic<'a>(
        &'a self,
        entities: Vec<StoredEntity>,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), AuthzError>> {
        Box::pin(async move { self.upsert_entities_atomic_sync(entities, actor, reason) })
    }

    fn export_delta<'a>(
        &'a self,
        since_revision: u64,
        now_us: i64,
    ) -> BoxFuture<'a, Result<StoreDelta, AuthzError>> {
        Box::pin(async move { self.export_delta_sync(since_revision, now_us) })
    }

    fn apply_delta<'a>(&'a self, delta: &'a StoreDelta) -> BoxFuture<'a, Result<(), AuthzError>> {
        Box::pin(async move {
            self.apply_delta_sync(delta)?;
            crate::auth::engine::closure_cache::invalidate();
            Ok(())
        })
    }
}
