use super::{RedisEntityStore, redis_err};
use crate::auth::engine::store::{
    StoredEdge, StoredEntity, StoredPolicy, StoredPolicyTemplate, StoredTemplateLink,
};
use fred::prelude::HashesInterface;
use futures_util::future::try_join_all;
use kxed_core::auth::{AuthzError, EntityUid};
use std::collections::{BTreeMap, BTreeSet};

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

    async fn hset_batch<T: serde::Serialize>(
        &self,
        key: String,
        items: &[T],
        field_of: impl Fn(&T) -> String,
        op: &'static str,
    ) -> Result<(), AuthzError> {
        if items.is_empty() {
            return Ok(());
        }
        let pairs: Vec<(String, String)> = items
            .iter()
            .map(|item| {
                let encoded = serde_json::to_string(item)
                    .map_err(|err| AuthzError::Internal(format!("serialize {op}: {err}")))?;
                Ok((field_of(item), encoded))
            })
            .collect::<Result<_, AuthzError>>()?;
        let _: i64 = self
            .client
            .hset(key, pairs)
            .await
            .map_err(|err| redis_err(op, err))?;
        Ok(())
    }

    pub(super) async fn write_entity(&self, entity: &StoredEntity) -> Result<(), AuthzError> {
        self.write_entities(std::slice::from_ref(entity)).await
    }

    pub(super) async fn write_entities(&self, entities: &[StoredEntity]) -> Result<(), AuthzError> {
        self.hset_batch(
            self.entities_key(),
            entities,
            |e| e.uid.to_string(),
            "hset entities",
        )
        .await
    }

    pub(super) async fn write_edge(&self, edge: &StoredEdge) -> Result<(), AuthzError> {
        self.write_edges(std::slice::from_ref(edge)).await
    }

    pub(super) async fn write_edges(&self, edges: &[StoredEdge]) -> Result<(), AuthzError> {
        if edges.is_empty() {
            return Ok(());
        }
        let mut by_child: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
        let mut by_parent: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
        let mut all_pairs: Vec<(String, String)> = Vec::with_capacity(edges.len());
        for edge in edges {
            let encoded = serde_json::to_string(edge)
                .map_err(|err| AuthzError::Internal(format!("serialize edge: {err}")))?;
            by_child
                .entry(self.edges_key(&edge.child))
                .or_default()
                .push((edge.parent.to_string(), encoded.clone()));
            by_parent
                .entry(self.parent_edges_key(&edge.parent))
                .or_default()
                .push((edge.child.to_string(), encoded.clone()));
            all_pairs.push((Self::edge_field(&edge.child, &edge.parent), encoded));
        }
        tokio::try_join!(
            try_join_all(by_child.into_iter().map(|(key, pairs)| async move {
                let _: i64 = self
                    .client
                    .hset(key, pairs)
                    .await
                    .map_err(|err| redis_err("hset edges", err))?;
                Ok::<_, AuthzError>(())
            })),
            try_join_all(by_parent.into_iter().map(|(key, pairs)| async move {
                let _: i64 = self
                    .client
                    .hset(key, pairs)
                    .await
                    .map_err(|err| redis_err("hset parent edges", err))?;
                Ok::<_, AuthzError>(())
            })),
            async {
                let _: i64 = self
                    .client
                    .hset(self.all_edges_key(), all_pairs)
                    .await
                    .map_err(|err| redis_err("hset all_edges", err))?;
                Ok::<_, AuthzError>(())
            },
        )?;
        Ok(())
    }

    pub(super) async fn write_policy(&self, policy: &StoredPolicy) -> Result<(), AuthzError> {
        self.write_policies(std::slice::from_ref(policy)).await
    }

    pub(super) async fn write_policies(&self, policies: &[StoredPolicy]) -> Result<(), AuthzError> {
        self.hset_batch(
            self.policies_key(),
            policies,
            |p| p.id.clone(),
            "hset policies",
        )
        .await
    }

    pub(super) async fn write_template(
        &self,
        template: &StoredPolicyTemplate,
    ) -> Result<(), AuthzError> {
        self.write_templates(std::slice::from_ref(template)).await
    }

    pub(super) async fn write_templates(
        &self,
        templates: &[StoredPolicyTemplate],
    ) -> Result<(), AuthzError> {
        self.hset_batch(
            self.policy_templates_key(),
            templates,
            |t| t.id.clone(),
            "hset policy_templates",
        )
        .await
    }

    pub(super) async fn write_template_link(
        &self,
        link: &StoredTemplateLink,
    ) -> Result<(), AuthzError> {
        self.write_template_links(std::slice::from_ref(link)).await
    }

    pub(super) async fn write_template_links(
        &self,
        links: &[StoredTemplateLink],
    ) -> Result<(), AuthzError> {
        self.hset_batch(
            self.template_links_key(),
            links,
            |l| l.link_id.clone(),
            "hset template_links",
        )
        .await
    }

    pub(super) async fn delete_edge(
        &self,
        child: &EntityUid,
        parent: &EntityUid,
    ) -> Result<(), AuthzError> {
        tokio::try_join!(
            Box::pin(async {
                let _: i64 = self
                    .client
                    .hdel(self.edges_key(child), parent.to_string())
                    .await
                    .map_err(|err| redis_err("hdel edge", err))?;
                Ok::<_, AuthzError>(())
            }),
            Box::pin(async {
                let _: i64 = self
                    .client
                    .hdel(self.parent_edges_key(parent), child.to_string())
                    .await
                    .map_err(|err| redis_err("hdel parent edge", err))?;
                Ok::<_, AuthzError>(())
            }),
            Box::pin(async {
                let _: i64 = self
                    .client
                    .hdel(self.all_edges_key(), Self::edge_field(child, parent))
                    .await
                    .map_err(|err| redis_err("hdel all_edges", err))?;
                Ok::<_, AuthzError>(())
            }),
        )?;
        Ok(())
    }

    pub(super) async fn cascade_delete_entity(&self, uid: &EntityUid) -> Result<(), AuthzError> {
        let (out_edges, in_edges) = tokio::try_join!(
            Box::pin(self.read_records::<StoredEdge>(self.edges_key(uid), "hgetall edges")),
            Box::pin(
                self.read_records::<StoredEdge>(self.parent_edges_key(uid), "hgetall parent_edges")
            ),
        )?;
        let mut parent_keys = BTreeSet::new();
        let mut child_keys = BTreeSet::new();
        let mut all_edge_fields = BTreeSet::new();
        for edge in out_edges {
            parent_keys.insert(self.parent_edges_key(&edge.parent));
            all_edge_fields.insert(Self::edge_field(uid, &edge.parent));
        }
        for edge in in_edges {
            child_keys.insert(self.edges_key(&edge.child));
            all_edge_fields.insert(Self::edge_field(&edge.child, uid));
        }
        let uid_str = uid.to_string();
        let all_fields: Vec<String> = all_edge_fields.into_iter().collect();
        tokio::try_join!(
            Box::pin(try_join_all(parent_keys.into_iter().map(|key| {
                let field = uid_str.clone();
                async move {
                    let _: i64 = self
                        .client
                        .hdel(key, field)
                        .await
                        .map_err(|err| redis_err("hdel parent edge", err))?;
                    Ok::<_, AuthzError>(())
                }
            }))),
            Box::pin(try_join_all(child_keys.into_iter().map(|key| {
                let field = uid_str.clone();
                async move {
                    let _: i64 = self
                        .client
                        .hdel(key, field)
                        .await
                        .map_err(|err| redis_err("hdel child edge", err))?;
                    Ok::<_, AuthzError>(())
                }
            }))),
            Box::pin(async {
                if !all_fields.is_empty() {
                    let _: i64 = self
                        .client
                        .hdel(self.all_edges_key(), all_fields)
                        .await
                        .map_err(|err| redis_err("hdel all_edges", err))?;
                }
                Ok::<_, AuthzError>(())
            }),
        )?;
        let edge_keys = [self.edges_key(uid), self.parent_edges_key(uid)];
        tokio::try_join!(
            Box::pin(async {
                let _: i64 = self
                    .client
                    .hdel(self.entities_key(), uid_str)
                    .await
                    .map_err(|err| redis_err("hdel entity", err))?;
                Ok::<_, AuthzError>(())
            }),
            Box::pin(self.del_keys(&edge_keys, "del entity edges")),
        )?;
        Ok(())
    }
}
