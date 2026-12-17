use super::RedisEntityStore;
use crate::auth::engine::store::{
    classify_delta_apply, normalize_authority_id, DeltaApplyAction, StoreDelta, StoredEdge,
    StoredEntity,
};
use fred::prelude::{HashesInterface, KeysInterface};
use kxed_core::auth::{AuthzError, EntityUid};

impl RedisEntityStore {
    pub(super) async fn export_delta_impl(
        &self,
        since_revision: u64,
        now_us: i64,
    ) -> Result<StoreDelta, AuthzError> {
        let revision = self.current_revision_impl().await?;
        let authority_id = Some(self.authority_id_impl().await?);
        if since_revision == 0 && revision == 0 {
            return Ok(StoreDelta {
                authority_id,
                revision: 0,
                is_full: true,
                ..StoreDelta::default()
            });
        }
        if revision <= since_revision {
            return Ok(StoreDelta {
                authority_id,
                revision,
                ..StoreDelta::default()
            });
        }
        let entity_entries: Vec<(String, String)> = self
            .client
            .hgetall(self.entities_key())
            .await
            .map_err(|err| {
                AuthzError::Unavailable(format!("redis hgetall entities failed: {err}"))
            })?;
        let mut entities = Vec::new();
        for (_, raw) in entity_entries {
            if let Ok(entity) = serde_json::from_str::<StoredEntity>(&raw) {
                entities.push(entity);
            }
        }
        entities.sort_by(|a, b| a.uid.cmp(&b.uid));

        let edge_entries: Vec<(String, String)> = self
            .client
            .hgetall(self.all_edges_key())
            .await
            .map_err(|err| {
            AuthzError::Unavailable(format!("redis hgetall all_edges failed: {err}"))
        })?;
        let mut edges = Vec::new();
        for (_, raw) in edge_entries {
            if let Ok(edge) = serde_json::from_str::<StoredEdge>(&raw) {
                if !edge.is_expired(now_us) {
                    edges.push(edge);
                }
            }
        }
        edges.sort_by(|a, b| (&a.child, &a.parent).cmp(&(&b.child, &b.parent)));

        let policies = self.list_policies_impl().await?;
        let policy_templates = self.list_policy_templates_impl().await?;
        let template_links = self.list_template_links_impl(now_us).await?;
        Ok(StoreDelta {
            authority_id,
            revision,
            is_full: true,
            entities,
            edges,
            policies,
            policy_templates,
            template_links,
            deleted_entities: Vec::new(),
            deleted_edges: Vec::new(),
            deleted_policy_templates: Vec::new(),
            deleted_template_links: Vec::new(),
        })
    }

    pub(super) async fn apply_delta_impl(&self, delta: &StoreDelta) -> Result<(), AuthzError> {
        let (current_auth, current_rev) = self.authoritative_state_impl().await?;
        let incoming_auth = normalize_authority_id(delta.authority_id.as_deref());
        let action = classify_delta_apply(
            current_auth.as_deref(),
            current_rev,
            incoming_auth,
            delta.revision,
            delta.is_full,
        )?;
        match action {
            DeltaApplyAction::Noop => return Ok(()),
            DeltaApplyAction::RecordAuthorityOnly => {
                if let Some(auth) = incoming_auth {
                    self.set_authoritative_authority_id(auth).await?;
                }
                return Ok(());
            }
            DeltaApplyAction::RebuildFull | DeltaApplyAction::Apply => {}
        }
        let replace_full = delta.is_full || action == DeltaApplyAction::RebuildFull;
        if replace_full {
            let existing_edges: Vec<(String, String)> = self
                .client
                .hgetall(self.all_edges_key())
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!("redis hgetall all_edges failed: {err}"))
                })?;
            for (_, raw) in existing_edges {
                if let Ok(edge) = serde_json::from_str::<StoredEdge>(&raw) {
                    let _: i64 =
                        self.client
                            .del(self.edges_key(&edge.child))
                            .await
                            .map_err(|err| {
                                AuthzError::Unavailable(format!("redis del edges failed: {err}"))
                            })?;
                    let _: i64 = self
                        .client
                        .del(self.parent_edges_key(&edge.parent))
                        .await
                        .map_err(|err| {
                            AuthzError::Unavailable(format!("redis del parent_edges failed: {err}"))
                        })?;
                }
            }
            let _: i64 = self.client.del(self.entities_key()).await.map_err(|err| {
                AuthzError::Unavailable(format!("redis del entities failed: {err}"))
            })?;
            let _: i64 = self.client.del(self.all_edges_key()).await.map_err(|err| {
                AuthzError::Unavailable(format!("redis del all_edges failed: {err}"))
            })?;
            let _: i64 = self.client.del(self.policies_key()).await.map_err(|err| {
                AuthzError::Unavailable(format!("redis del policies failed: {err}"))
            })?;
        } else {
            for uid in &delta.deleted_entities {
                self.cascade_delete_entity_in_delta(uid).await?;
            }
            for (child, parent) in &delta.deleted_edges {
                let _: i64 = self
                    .client
                    .hdel(self.edges_key(child), parent.to_string())
                    .await
                    .map_err(|err| {
                        AuthzError::Unavailable(format!("redis hdel edge failed: {err}"))
                    })?;
                let _: i64 = self
                    .client
                    .hdel(self.parent_edges_key(parent), child.to_string())
                    .await
                    .map_err(|err| {
                        AuthzError::Unavailable(format!("redis hdel parent edge failed: {err}"))
                    })?;
                let _: i64 = self
                    .client
                    .hdel(self.all_edges_key(), Self::edge_field(child, parent))
                    .await
                    .map_err(|err| {
                        AuthzError::Unavailable(format!("redis hdel all_edges failed: {err}"))
                    })?;
            }
        }

        for entity in &delta.entities {
            let encoded = serde_json::to_string(entity)
                .map_err(|err| AuthzError::Internal(format!("serialize entity: {err}")))?;
            let _: i64 = self
                .client
                .hset(self.entities_key(), (entity.uid.to_string(), encoded))
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!("redis hset entity failed: {err}"))
                })?;
        }
        for edge in &delta.edges {
            let encoded = serde_json::to_string(edge)
                .map_err(|err| AuthzError::Internal(format!("serialize edge: {err}")))?;
            let _: i64 = self
                .client
                .hset(
                    self.edges_key(&edge.child),
                    (edge.parent.to_string(), encoded.clone()),
                )
                .await
                .map_err(|err| AuthzError::Unavailable(format!("redis hset edge failed: {err}")))?;
            let _: i64 = self
                .client
                .hset(
                    self.parent_edges_key(&edge.parent),
                    (edge.child.to_string(), encoded.clone()),
                )
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!("redis hset parent edge failed: {err}"))
                })?;
            let _: i64 = self
                .client
                .hset(
                    self.all_edges_key(),
                    (Self::edge_field(&edge.child, &edge.parent), encoded),
                )
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!("redis hset all_edges failed: {err}"))
                })?;
        }
        if !delta.policies.is_empty() {
            let _: i64 = self.client.del(self.policies_key()).await.map_err(|err| {
                AuthzError::Unavailable(format!("redis del policies failed: {err}"))
            })?;
            for policy in &delta.policies {
                let encoded = serde_json::to_string(policy)
                    .map_err(|err| AuthzError::Internal(format!("serialize policy: {err}")))?;
                let _: i64 = self
                    .client
                    .hset(self.policies_key(), (policy.id.clone(), encoded))
                    .await
                    .map_err(|err| {
                        AuthzError::Unavailable(format!("redis hset policy failed: {err}"))
                    })?;
            }
        }
        self.apply_templates_delta_impl(delta, replace_full).await?;
        if let Some(auth) = incoming_auth {
            self.set_authoritative_authority_id(auth).await?;
        }
        let _: () = self
            .client
            .set(
                self.authoritative_revision_key(),
                delta.revision as i64,
                None,
                None,
                false,
            )
            .await
            .map_err(|err| {
                AuthzError::Unavailable(format!("redis set authoritative_revision failed: {err}"))
            })?;
        Ok(())
    }

    async fn set_authoritative_authority_id(&self, auth: &str) -> Result<(), AuthzError> {
        let _: () = self
            .client
            .set(
                self.authoritative_authority_id_key(),
                auth,
                None,
                None,
                false,
            )
            .await
            .map_err(|err| {
                AuthzError::Unavailable(format!(
                    "redis set authoritative_authority_id failed: {err}"
                ))
            })?;
        Ok(())
    }

    async fn cascade_delete_entity_in_delta(&self, uid: &EntityUid) -> Result<(), AuthzError> {
        let child_edges: Vec<(String, String)> = self
            .client
            .hgetall(self.edges_key(uid))
            .await
            .map_err(|err| AuthzError::Unavailable(format!("redis hgetall edges failed: {err}")))?;
        for (_, edge_json) in child_edges {
            if let Ok(edge) = serde_json::from_str::<StoredEdge>(&edge_json) {
                let _: i64 = self
                    .client
                    .hdel(self.parent_edges_key(&edge.parent), uid.to_string())
                    .await
                    .map_err(|err| {
                        AuthzError::Unavailable(format!("redis hdel parent edge failed: {err}"))
                    })?;
                let _: i64 = self
                    .client
                    .hdel(self.all_edges_key(), Self::edge_field(uid, &edge.parent))
                    .await
                    .map_err(|err| {
                        AuthzError::Unavailable(format!("redis hdel all_edges failed: {err}"))
                    })?;
            }
        }
        let parent_edges: Vec<(String, String)> = self
            .client
            .hgetall(self.parent_edges_key(uid))
            .await
            .map_err(|err| {
                AuthzError::Unavailable(format!("redis hgetall parent_edges failed: {err}"))
            })?;
        for (_, edge_json) in parent_edges {
            if let Ok(edge) = serde_json::from_str::<StoredEdge>(&edge_json) {
                let _: i64 = self
                    .client
                    .hdel(self.edges_key(&edge.child), uid.to_string())
                    .await
                    .map_err(|err| {
                        AuthzError::Unavailable(format!("redis hdel child edge failed: {err}"))
                    })?;
                let _: i64 = self
                    .client
                    .hdel(self.all_edges_key(), Self::edge_field(&edge.child, uid))
                    .await
                    .map_err(|err| {
                        AuthzError::Unavailable(format!("redis hdel all_edges failed: {err}"))
                    })?;
            }
        }
        let _: i64 = self
            .client
            .hdel(self.entities_key(), uid.to_string())
            .await
            .map_err(|err| AuthzError::Unavailable(format!("redis hdel entity failed: {err}")))?;
        let _: i64 = self
            .client
            .del(self.edges_key(uid))
            .await
            .map_err(|err| AuthzError::Unavailable(format!("redis del edges failed: {err}")))?;
        let _: i64 = self
            .client
            .del(self.parent_edges_key(uid))
            .await
            .map_err(|err| {
                AuthzError::Unavailable(format!("redis del parent_edges failed: {err}"))
            })?;
        Ok(())
    }
}
