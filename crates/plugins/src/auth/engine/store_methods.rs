use kxed_core::auth::{AuthzError, BoxFuture};
use std::future::Future;

pub(super) fn invalidate_after<'a, T>(
    operation: impl Future<Output = Result<T, AuthzError>> + Send + 'a,
) -> BoxFuture<'a, Result<T, AuthzError>> {
    Box::pin(async move {
        let value = operation.await?;
        super::closure_cache::invalidate();
        Ok(value)
    })
}

macro_rules! shared_entity_methods {
    () => {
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
            invalidate_after(self.upsert_entity_impl(entity, actor, reason))
        }

        fn delete_entity<'a>(
            &'a self,
            uid: &'a EntityUid,
            actor: &'a Actor,
            reason: &'a str,
        ) -> BoxFuture<'a, Result<(), AuthzError>> {
            invalidate_after(self.delete_entity_impl(uid, actor, reason))
        }

        fn grant_edge<'a>(
            &'a self,
            edge: StoredEdge,
            actor: &'a Actor,
            reason: &'a str,
        ) -> BoxFuture<'a, Result<(), AuthzError>> {
            invalidate_after(self.grant_edge_impl(edge, actor, reason))
        }

        fn revoke_edge<'a>(
            &'a self,
            child: &'a EntityUid,
            parent: &'a EntityUid,
            actor: &'a Actor,
            reason: &'a str,
        ) -> BoxFuture<'a, Result<(), AuthzError>> {
            invalidate_after(self.revoke_edge_impl(child, parent, actor, reason))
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
            invalidate_after(self.put_policy_impl(policy, actor, reason))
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
            invalidate_after(self.put_policy_template_impl(template, actor, reason))
        }

        fn delete_policy_template<'a>(
            &'a self,
            template_id: &'a str,
            actor: &'a Actor,
            reason: &'a str,
        ) -> BoxFuture<'a, Result<u64, AuthzError>> {
            invalidate_after(self.delete_policy_template_impl(template_id, actor, reason))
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
            invalidate_after(self.link_template_impl(link, actor, reason))
        }

        fn unlink_template<'a>(
            &'a self,
            link_id: &'a str,
            actor: &'a Actor,
            reason: &'a str,
        ) -> BoxFuture<'a, Result<u64, AuthzError>> {
            invalidate_after(self.unlink_template_impl(link_id, actor, reason))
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

        fn apply_delta<'a>(
            &'a self,
            delta: &'a StoreDelta,
        ) -> BoxFuture<'a, Result<(), AuthzError>> {
            invalidate_after(self.apply_delta_impl(delta))
        }
    };
}

pub(super) use shared_entity_methods;
