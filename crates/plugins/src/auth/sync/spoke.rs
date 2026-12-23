use super::spoke_manifest::{ManifestRegisterDiagnostics, ManifestRegistration};
use super::{AppAuthzManifest, AuthzDeltaSnapshot};
use crate::auth::engine::store::{
    classify_delta_apply, normalize_authority_id, now_utc_us, DeltaApplyAction,
};
use crate::auth::engine::{CedarAuthorizer, StoreDelta, StoredPolicyTemplate, StoredTemplateLink};
use kxed_core::auth::{AuthzError, BoxFuture};
use parking_lot::RwLock;
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

type FullSnapshotHook = Arc<dyn Fn() -> BoxFuture<'static, ()> + Send + Sync>;

/// Spoke 侧同步适配器：应用来自 Hub 的全量/增量快照并原子刷新本地 `EntityStore` 与 `CedarAuthorizer`。
pub struct AuthSyncSpoke {
    pub(super) manifest: AppAuthzManifest,
    pub(super) local_digest: String,
    pub(super) authorizer: Arc<CedarAuthorizer>,
    pub(super) hub_peer: String,
    full_snapshot_hooks: RwLock<Vec<FullSnapshotHook>>,
    pub(super) manifest_registration: RwLock<ManifestRegistration>,
    pub(super) register_diagnostics: RwLock<ManifestRegisterDiagnostics>,
    #[cfg(feature = "mesh")]
    pub(super) register_lock: tokio::sync::Mutex<()>,
    #[cfg(feature = "mesh")]
    pub(super) mesh: RwLock<Option<crate::mesh::MeshClient>>,
}

impl AuthSyncSpoke {
    pub fn new(manifest: AppAuthzManifest, authorizer: Arc<CedarAuthorizer>) -> Self {
        let local_digest = manifest.digest();
        Self {
            manifest,
            local_digest,
            authorizer,
            hub_peer: "hub".to_owned(),
            full_snapshot_hooks: RwLock::new(Vec::new()),
            manifest_registration: RwLock::new(ManifestRegistration::NeverRegistered),
            register_diagnostics: RwLock::new(ManifestRegisterDiagnostics::default()),
            #[cfg(feature = "mesh")]
            register_lock: tokio::sync::Mutex::new(()),
            #[cfg(feature = "mesh")]
            mesh: RwLock::new(None),
        }
    }

    /// 全量快照会整表替换本地实体、边与策略，Spoke 本地写入方（如无状态 SSO 角色边）借此在替换后补回自己的数据。
    #[cfg(feature = "livecell-fly")]
    pub(crate) fn on_full_snapshot(
        &self,
        hook: impl Fn() -> BoxFuture<'static, ()> + Send + Sync + 'static,
    ) {
        self.full_snapshot_hooks.write().push(Arc::new(hook));
    }

    #[must_use]
    pub fn with_hub_peer(mut self, hub_peer: impl Into<String>) -> Self {
        self.hub_peer = hub_peer.into();
        self
    }

    pub fn hub_peer(&self) -> &str {
        &self.hub_peer
    }

    pub fn manifest(&self) -> &AppAuthzManifest {
        &self.manifest
    }

    pub fn authorizer(&self) -> &Arc<CedarAuthorizer> {
        &self.authorizer
    }

    fn has_policy_or_template_payload(delta: &AuthzDeltaSnapshot) -> bool {
        delta.is_full
            || !delta.policies.is_empty()
            || !delta.policy_templates.is_empty()
            || !delta.template_links.is_empty()
            || !delta.deleted_policy_templates.is_empty()
            || !delta.deleted_template_links.is_empty()
    }

    async fn build_effective_policy_inputs(
        &self,
        delta: &AuthzDeltaSnapshot,
        replace_full: bool,
    ) -> Result<(String, Vec<StoredPolicyTemplate>, Vec<StoredTemplateLink>), AuthzError> {
        let mut combined = self.authorizer.base_policies().to_owned();
        combined.push('\n');
        if replace_full || !delta.policies.is_empty() {
            for policy in &delta.policies {
                if policy.enabled {
                    combined.push_str(&policy.source);
                    combined.push('\n');
                }
            }
        } else {
            for policy in self.authorizer.store().list_policies().await? {
                if policy.enabled {
                    combined.push_str(&policy.source);
                    combined.push('\n');
                }
            }
        }

        let app_slug = self.manifest.app_slug.as_str();
        let mut tpl_map: BTreeMap<String, StoredPolicyTemplate> = if replace_full {
            BTreeMap::new()
        } else {
            self.authorizer
                .store()
                .list_policy_templates()
                .await?
                .into_iter()
                .map(|tpl| (tpl.id.clone(), tpl))
                .collect()
        };
        let deleted_tpls: HashSet<&str> = delta
            .deleted_policy_templates
            .iter()
            .map(String::as_str)
            .collect();
        for tpl_id in &deleted_tpls {
            tpl_map.remove(*tpl_id);
        }
        for tpl in &delta.policy_templates {
            if tpl.enabled {
                tpl_map.insert(tpl.id.clone(), tpl.clone());
            } else {
                tpl_map.remove(&tpl.id);
            }
        }
        tpl_map.retain(|_, tpl| {
            tpl.enabled
                && tpl
                    .app_slug
                    .as_deref()
                    .is_none_or(|owner| owner == app_slug)
        });

        let now_us = now_utc_us();
        let mut link_map: BTreeMap<String, StoredTemplateLink> = if replace_full {
            BTreeMap::new()
        } else {
            self.authorizer
                .store()
                .list_template_links(now_us)
                .await?
                .into_iter()
                .map(|link| (link.link_id.clone(), link))
                .collect()
        };
        if !deleted_tpls.is_empty() {
            link_map.retain(|_, link| !deleted_tpls.contains(link.template_id.as_str()));
        }
        for link_id in &delta.deleted_template_links {
            link_map.remove(link_id);
        }
        for link in &delta.template_links {
            if !link.is_expired(now_us) {
                link_map.insert(link.link_id.clone(), link.clone());
            }
        }
        link_map.retain(|_, link| tpl_map.contains_key(&link.template_id));

        Ok((
            combined,
            tpl_map.into_values().collect(),
            link_map.into_values().collect(),
        ))
    }

    /// 将 Hub 推送或拉取到的 [`AuthzDeltaSnapshot`] 原子应用到本地 `EntityStore` 与 `CedarAuthorizer`。
    pub async fn apply_delta(&self, delta: &AuthzDeltaSnapshot) -> Result<(), AuthzError> {
        let incoming_auth = normalize_authority_id(delta.authority_id.as_deref());
        let (store_auth, store_rev) = self.authorizer.store().authoritative_state().await?;
        let authz_auth = self.authorizer.authority_id();
        let authz_rev = self.authorizer.revision();

        let store_action = classify_delta_apply(
            store_auth.as_deref(),
            store_rev,
            incoming_auth,
            delta.revision,
            delta.is_full,
        )?;
        let authz_action = classify_delta_apply(
            authz_auth.as_deref(),
            authz_rev,
            incoming_auth,
            delta.revision,
            delta.is_full,
        )?;
        if store_action == DeltaApplyAction::Noop && authz_action == DeltaApplyAction::Noop {
            self.reconcile_manifest_authority(incoming_auth);
            return Ok(());
        }

        let has_policy_payload = Self::has_policy_or_template_payload(delta);
        let pre_replace_full = delta.is_full || authz_action == DeltaApplyAction::RebuildFull;
        let mut prepared = if has_policy_payload
            && pre_replace_full
            && matches!(
                authz_action,
                DeltaApplyAction::Apply | DeltaApplyAction::RebuildFull
            ) {
            let (combined, templates, links) =
                self.build_effective_policy_inputs(delta, true).await?;
            let target_auth = incoming_auth
                .or(authz_auth.as_deref())
                .or(store_auth.as_deref())
                .map(str::to_owned);
            Some(
                self.authorizer
                    .prepare_policies_with_templates(
                        combined,
                        templates,
                        links,
                        target_auth,
                        delta.revision,
                    )
                    .await?,
            )
        } else {
            None
        };

        let mut replaced_full = false;
        {
            let _snapshot_guard = self.authorizer.write_snapshot_guard().await;
            let (store_auth, store_rev) = self.authorizer.store().authoritative_state().await?;
            let authz_auth = self.authorizer.authority_id();
            let authz_rev = self.authorizer.revision();
            let store_action = classify_delta_apply(
                store_auth.as_deref(),
                store_rev,
                incoming_auth,
                delta.revision,
                delta.is_full,
            )?;
            let authz_action = classify_delta_apply(
                authz_auth.as_deref(),
                authz_rev,
                incoming_auth,
                delta.revision,
                delta.is_full,
            )?;
            if store_action == DeltaApplyAction::Noop && authz_action == DeltaApplyAction::Noop {
                return Ok(());
            }

            let replace_full = delta.is_full || authz_action == DeltaApplyAction::RebuildFull;
            if has_policy_payload
                && matches!(
                    authz_action,
                    DeltaApplyAction::Apply | DeltaApplyAction::RebuildFull
                )
                && prepared.is_none()
            {
                let (combined, templates, links) = self
                    .build_effective_policy_inputs(delta, replace_full)
                    .await?;
                let target_auth = incoming_auth
                    .or(authz_auth.as_deref())
                    .or(store_auth.as_deref())
                    .map(str::to_owned);
                prepared = Some(
                    self.authorizer
                        .prepare_policies_with_templates(
                            combined,
                            templates,
                            links,
                            target_auth,
                            delta.revision,
                        )
                        .await?,
                );
            }

            if store_action != DeltaApplyAction::Noop {
                let store_delta = StoreDelta::from(delta);
                self.authorizer.store().apply_delta(&store_delta).await?;
                replaced_full = delta.is_full
                    && matches!(
                        store_action,
                        DeltaApplyAction::Apply | DeltaApplyAction::RebuildFull
                    );
            }

            match authz_action {
                DeltaApplyAction::Noop => {}
                DeltaApplyAction::RecordAuthorityOnly => {
                    self.authorizer.record_authority_id(incoming_auth);
                }
                DeltaApplyAction::Apply | DeltaApplyAction::RebuildFull => {
                    if let Some(prepared) = prepared {
                        self.authorizer.publish_prepared_policies(prepared);
                    } else {
                        self.authorizer
                            .advance_sync_state(incoming_auth, delta.revision);
                    }
                }
            }
            self.reconcile_manifest_authority(incoming_auth);
        }
        // 放掉快照写锁后再回调：回调里的写入要走普通 EntityStore 路径。
        if replaced_full {
            let hooks = self.full_snapshot_hooks.read().clone();
            for hook in hooks {
                hook().await;
            }
        }
        Ok(())
    }
}
