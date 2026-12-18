use super::{redis_err, RedisEntityStore};
use crate::auth::engine::store::{
    StoredEdge, StoredEntity, StoredPolicy, StoredPolicyTemplate, StoredTemplateLink,
};
use fred::prelude::{HashesInterface, KeysInterface};
use kxed_core::auth::{AuthzError, EntityUid};

impl RedisEntityStore {
    pub(super) async fn read_records<T: serde::de::DeserializeOwned>(
        &self,
        key: String,
        operation: &'static str,
    ) -> Result<impl Iterator<Item = T>, AuthzError> {
        let entries: Vec<(String, String)> = self
            .client
            .hgetall(key)
            .await
            .map_err(|err| redis_err(operation, err))?;
        Ok(entries
            .into_iter()
            .filter_map(|(_, raw)| serde_json::from_str(&raw).ok()))
    }

    pub(super) async fn write_entity(&self, entity: &StoredEntity) -> Result<(), AuthzError> {
        let encoded = serde_json::to_string(entity)
            .map_err(|err| AuthzError::Internal(format!("serialize entity: {err}")))?;
        let _: i64 = self
            .client
            .hset(self.entities_key(), (entity.uid.to_string(), encoded))
            .await
            .map_err(|err| redis_err("hset entity", err))?;
        Ok(())
    }

    pub(super) async fn write_edge(&self, edge: &StoredEdge) -> Result<(), AuthzError> {
        let encoded = serde_json::to_string(edge)
            .map_err(|err| AuthzError::Internal(format!("serialize edge: {err}")))?;
        let _: i64 = self
            .client
            .hset(
                self.edges_key(&edge.child),
                (edge.parent.to_string(), encoded.clone()),
            )
            .await
            .map_err(|err| redis_err("hset edge", err))?;
        let _: i64 = self
            .client
            .hset(
                self.parent_edges_key(&edge.parent),
                (edge.child.to_string(), encoded.clone()),
            )
            .await
            .map_err(|err| redis_err("hset parent edge", err))?;
        let _: i64 = self
            .client
            .hset(
                self.all_edges_key(),
                (Self::edge_field(&edge.child, &edge.parent), encoded),
            )
            .await
            .map_err(|err| redis_err("hset all_edges", err))?;
        Ok(())
    }

    pub(super) async fn write_policy(&self, policy: &StoredPolicy) -> Result<(), AuthzError> {
        let encoded = serde_json::to_string(policy)
            .map_err(|err| AuthzError::Internal(format!("serialize policy: {err}")))?;
        let _: i64 = self
            .client
            .hset(self.policies_key(), (policy.id.clone(), encoded))
            .await
            .map_err(|err| redis_err("hset policy", err))?;
        Ok(())
    }

    pub(super) async fn write_template(
        &self,
        template: &StoredPolicyTemplate,
    ) -> Result<(), AuthzError> {
        let encoded = serde_json::to_string(template)
            .map_err(|err| AuthzError::Internal(format!("serialize policy template: {err}")))?;
        let _: i64 = self
            .client
            .hset(self.policy_templates_key(), (template.id.clone(), encoded))
            .await
            .map_err(|err| redis_err("hset policy_template", err))?;
        Ok(())
    }

    pub(super) async fn write_template_link(
        &self,
        link: &StoredTemplateLink,
    ) -> Result<(), AuthzError> {
        let encoded = serde_json::to_string(link)
            .map_err(|err| AuthzError::Internal(format!("serialize template link: {err}")))?;
        let _: i64 = self
            .client
            .hset(self.template_links_key(), (link.link_id.clone(), encoded))
            .await
            .map_err(|err| redis_err("hset template_link", err))?;
        Ok(())
    }

    pub(super) async fn delete_edge(
        &self,
        child: &EntityUid,
        parent: &EntityUid,
    ) -> Result<(), AuthzError> {
        let _: i64 = self
            .client
            .hdel(self.edges_key(child), parent.to_string())
            .await
            .map_err(|err| redis_err("hdel edge", err))?;
        let _: i64 = self
            .client
            .hdel(self.parent_edges_key(parent), child.to_string())
            .await
            .map_err(|err| redis_err("hdel parent edge", err))?;
        let _: i64 = self
            .client
            .hdel(self.all_edges_key(), Self::edge_field(child, parent))
            .await
            .map_err(|err| redis_err("hdel all_edges", err))?;
        Ok(())
    }

    pub(super) async fn cascade_delete_entity(&self, uid: &EntityUid) -> Result<(), AuthzError> {
        for edge in self
            .read_records::<StoredEdge>(self.edges_key(uid), "hgetall edges")
            .await?
        {
            let _: i64 = self
                .client
                .hdel(self.parent_edges_key(&edge.parent), uid.to_string())
                .await
                .map_err(|err| redis_err("hdel parent edge", err))?;
            let _: i64 = self
                .client
                .hdel(self.all_edges_key(), Self::edge_field(uid, &edge.parent))
                .await
                .map_err(|err| redis_err("hdel all_edges", err))?;
        }
        for edge in self
            .read_records::<StoredEdge>(self.parent_edges_key(uid), "hgetall parent_edges")
            .await?
        {
            let _: i64 = self
                .client
                .hdel(self.edges_key(&edge.child), uid.to_string())
                .await
                .map_err(|err| redis_err("hdel child edge", err))?;
            let _: i64 = self
                .client
                .hdel(self.all_edges_key(), Self::edge_field(&edge.child, uid))
                .await
                .map_err(|err| redis_err("hdel all_edges", err))?;
        }
        let _: i64 = self
            .client
            .hdel(self.entities_key(), uid.to_string())
            .await
            .map_err(|err| redis_err("hdel entity", err))?;
        let _: i64 = self
            .client
            .del(self.edges_key(uid))
            .await
            .map_err(|err| redis_err("del edges", err))?;
        let _: i64 = self
            .client
            .del(self.parent_edges_key(uid))
            .await
            .map_err(|err| redis_err("del parent_edges", err))?;
        Ok(())
    }
}
