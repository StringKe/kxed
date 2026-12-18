use super::SqlEntityStore;
use crate::auth::engine::store::{
    EntityStore, StoreDelta, StoredEdge, StoredEntity, StoredManifest, StoredPolicy,
    StoredPolicyTemplate, StoredTemplateLink,
};
use crate::auth::engine::store_methods::{invalidate_after, shared_entity_methods};
use kxed_core::audit::Actor;
use kxed_core::auth::{AuthzError, BoxFuture, EntityUid};
use std::collections::HashMap;

impl EntityStore for SqlEntityStore {
    shared_entity_methods!();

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
        invalidate_after(self.create_entity_unique_impl(entity, actor, reason))
    }

    fn upsert_entities_atomic<'a>(
        &'a self,
        entities: Vec<StoredEntity>,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), AuthzError>> {
        invalidate_after(self.upsert_entities_atomic_impl(entities, actor, reason))
    }
}
