use super::{redis_err, RedisEntityStore};
use crate::auth::engine::store::{
    classify_delta_apply, normalize_authority_id, DeltaApplyAction, StoreDelta, StoredEdge,
    StoredEntity,
};
use fred::prelude::KeysInterface;
use kxed_core::auth::AuthzError;
use std::collections::BTreeSet;

impl RedisEntityStore {
    pub(super) async fn export_delta_impl(
        &self,
        since_revision: u64,
        now_us: i64,
    ) -> Result<StoreDelta, AuthzError> {
        let (revision, authority_id) =
            tokio::try_join!(self.current_revision_impl(), self.authority_id_impl())?;
        let authority_id = Some(authority_id);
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
        let (raw_entities, raw_edges, policies, policy_templates, template_links) = tokio::try_join!(
            self.read_records::<StoredEntity>(self.entities_key(), "hgetall entities"),
            self.read_records::<StoredEdge>(self.all_edges_key(), "hgetall all_edges"),
            self.list_policies_impl(),
            self.list_policy_templates_impl(),
            self.list_template_links_impl(now_us),
        )?;
        let mut entities: Vec<_> = raw_entities.collect();
        entities.sort_by(|a, b| a.uid.cmp(&b.uid));

        let mut edges: Vec<_> = raw_edges.filter(|edge| !edge.is_expired(now_us)).collect();
        edges.sort_by(|a, b| (&a.child, &a.parent).cmp(&(&b.child, &b.parent)));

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
            let mut keys_to_delete = BTreeSet::new();
            for edge in self
                .read_records::<StoredEdge>(self.all_edges_key(), "hgetall all_edges")
                .await?
            {
                keys_to_delete.insert(self.edges_key(&edge.child));
                keys_to_delete.insert(self.parent_edges_key(&edge.parent));
            }
            keys_to_delete.insert(self.entities_key());
            keys_to_delete.insert(self.all_edges_key());
            keys_to_delete.insert(self.policies_key());
            keys_to_delete.insert(self.policy_templates_key());
            keys_to_delete.insert(self.template_links_key());
            let keys: Vec<String> = keys_to_delete.into_iter().collect();
            self.del_keys(&keys, "del full snapshot").await?;
        } else {
            for uid in &delta.deleted_entities {
                self.cascade_delete_entity(uid).await?;
            }
            for (child, parent) in &delta.deleted_edges {
                self.delete_edge(child, parent).await?;
            }
        }

        tokio::try_join!(
            self.write_entities(&delta.entities),
            self.write_edges(&delta.edges),
            async {
                if !delta.policies.is_empty() {
                    if !replace_full {
                        let _: i64 = self
                            .client
                            .del(self.policies_key())
                            .await
                            .map_err(|err| redis_err("del policies", err))?;
                    }
                    self.write_policies(&delta.policies).await?;
                }
                Ok::<_, AuthzError>(())
            },
            self.apply_templates_delta_impl(delta, replace_full),
        )?;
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
            .map_err(|err| redis_err("set authoritative_revision", err))?;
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
            .map_err(|err| redis_err("set authoritative_authority_id", err))?;
        Ok(())
    }
}
