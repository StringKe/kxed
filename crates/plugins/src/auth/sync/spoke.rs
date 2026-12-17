use super::{AppAuthzManifest, AuthzDeltaSnapshot};
use crate::auth::engine::store::{classify_delta_apply, normalize_authority_id, DeltaApplyAction};
use crate::auth::engine::{CedarAuthorizer, StoreDelta};
use kxed_core::auth::{AuthzError, BoxFuture};
use parking_lot::RwLock;
use std::sync::Arc;

type FullSnapshotHook = Arc<dyn Fn() -> BoxFuture<'static, ()> + Send + Sync>;

/// Spoke 侧同步适配器：应用来自 Hub 的全量/增量快照并原子刷新本地 `EntityStore` 与 `CedarAuthorizer`。
pub struct AuthSyncSpoke {
    pub(super) manifest: AppAuthzManifest,
    pub(super) authorizer: Arc<CedarAuthorizer>,
    pub(super) hub_peer: String,
    full_snapshot_hooks: RwLock<Vec<FullSnapshotHook>>,
    #[cfg(feature = "mesh")]
    pub(super) mesh: RwLock<Option<crate::mesh::MeshClient>>,
}

impl AuthSyncSpoke {
    pub fn new(manifest: AppAuthzManifest, authorizer: Arc<CedarAuthorizer>) -> Self {
        Self {
            manifest,
            authorizer,
            hub_peer: "hub".to_owned(),
            full_snapshot_hooks: RwLock::new(Vec::new()),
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

    fn build_combined_policy_source(&self, delta: &AuthzDeltaSnapshot) -> String {
        let mut combined = self.authorizer.base_policies().to_owned();
        combined.push('\n');
        for policy in &delta.policies {
            if policy.enabled {
                combined.push_str(&policy.source);
                combined.push('\n');
            }
        }
        combined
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
            return Ok(());
        }

        let has_policy_payload = !delta.policies.is_empty() || delta.is_full;
        let mut prepared = if has_policy_payload
            && matches!(
                authz_action,
                DeltaApplyAction::Apply | DeltaApplyAction::RebuildFull
            ) {
            let combined = self.build_combined_policy_source(delta);
            let target_auth = incoming_auth
                .or(authz_auth.as_deref())
                .or(store_auth.as_deref())
                .map(str::to_owned);
            Some(
                self.authorizer
                    .prepare_policies(&combined, target_auth, delta.revision)?,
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

            if has_policy_payload
                && matches!(
                    authz_action,
                    DeltaApplyAction::Apply | DeltaApplyAction::RebuildFull
                )
                && prepared.is_none()
            {
                let combined = self.build_combined_policy_source(delta);
                let target_auth = incoming_auth
                    .or(authz_auth.as_deref())
                    .or(store_auth.as_deref())
                    .map(str::to_owned);
                prepared = Some(self.authorizer.prepare_policies(
                    &combined,
                    target_auth,
                    delta.revision,
                )?);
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
