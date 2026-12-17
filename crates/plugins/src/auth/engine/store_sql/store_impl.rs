use super::SqlEntityStore;
use crate::auth::engine::store::{
    EntityStore, StoreDelta, StoredEdge, StoredEntity, StoredManifest, StoredPolicy,
    StoredPolicyTemplate, StoredTemplateLink,
};
use kxed_core::audit::Actor;
use kxed_core::auth::{AuthzError, BoxFuture, EntityUid};
use std::collections::HashMap;

impl EntityStore for SqlEntityStore {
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
        Box::pin(async move {
            let backend = self.db.get_database_backend();
            self.current_revision_on(&self.db, backend).await
        })
    }

    fn authoritative_revision<'a>(&'a self) -> BoxFuture<'a, Result<u64, AuthzError>> {
        Box::pin(async move {
            let backend = self.db.get_database_backend();
            self.authoritative_revision_on(&self.db, backend).await
        })
    }

    fn authority_id<'a>(&'a self) -> BoxFuture<'a, Result<Option<String>, AuthzError>> {
        Box::pin(async move {
            let backend = self.db.get_database_backend();
            self.authority_id_on(&self.db, backend).await.map(Some)
        })
    }

    fn authoritative_state<'a>(
        &'a self,
    ) -> BoxFuture<'a, Result<(Option<String>, u64), AuthzError>> {
        Box::pin(async move {
            let backend = self.db.get_database_backend();
            self.authoritative_state_on(&self.db, backend).await
        })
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

    fn list_edges_by_children<'a>(
        &'a self,
        children: &'a [EntityUid],
        now_us: i64,
    ) -> BoxFuture<'a, Result<HashMap<EntityUid, Vec<StoredEdge>>, AuthzError>> {
        Box::pin(self.list_edges_by_children_impl(children, now_us))
    }

    fn list_entity_created_at_by_type<'a>(
        &'a self,
        entity_type: &'a str,
    ) -> BoxFuture<'a, Result<HashMap<String, i64>, AuthzError>> {
        Box::pin(self.list_entity_created_at_by_type_impl(entity_type))
    }

    fn paginate_entity_ids_by_created_at<'a>(
        &'a self,
        entity_type: &'a str,
        descending: bool,
        limit: u64,
        offset: u64,
    ) -> BoxFuture<'a, Result<(Vec<String>, u64), AuthzError>> {
        Box::pin(self.paginate_entity_ids_by_created_at_impl(
            entity_type,
            descending,
            limit,
            offset,
        ))
    }

    fn create_entity_unique<'a>(
        &'a self,
        entity: StoredEntity,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), AuthzError>> {
        Box::pin(async move {
            self.create_entity_unique_impl(entity, actor, reason)
                .await?;
            crate::auth::engine::closure_cache::invalidate();
            Ok(())
        })
    }

    fn upsert_entities_atomic<'a>(
        &'a self,
        entities: Vec<StoredEntity>,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), AuthzError>> {
        Box::pin(async move {
            self.upsert_entities_atomic_impl(entities, actor, reason)
                .await?;
            crate::auth::engine::closure_cache::invalidate();
            Ok(())
        })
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
