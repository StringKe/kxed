use super::{AppAuthzManifest, AuthzDeltaSnapshot};
use crate::auth::engine::store::{
    classify_delta_apply, is_authority_switched, normalize_authority_id, DeltaApplyAction,
};
use crate::auth::engine::{CedarAuthorizer, StoreDelta};
use kxed_core::auth::{AuthzError, BoxFuture};
use parking_lot::RwLock;
use std::sync::Arc;

type FullSnapshotHook = Arc<dyn Fn() -> BoxFuture<'static, ()> + Send + Sync>;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum ManifestRegistration {
    #[default]
    NeverRegistered,
    /// 已向该 Hub 权威实例完成注册（`None` 仅兼容未返回 `authority_id` 的旧 Hub 回执）。
    Registered(Option<String>),
    /// 检测到 Hub 权威实例切换后失效，需自动幂等重注册。
    Invalidated,
}

/// Spoke 侧同步适配器：应用来自 Hub 的全量/增量快照并原子刷新本地 `EntityStore` 与 `CedarAuthorizer`。
pub struct AuthSyncSpoke {
    pub(super) manifest: AppAuthzManifest,
    pub(super) authorizer: Arc<CedarAuthorizer>,
    pub(super) hub_peer: String,
    full_snapshot_hooks: RwLock<Vec<FullSnapshotHook>>,
    pub(super) manifest_registration: RwLock<ManifestRegistration>,
    #[cfg(feature = "mesh")]
    pub(super) register_lock: tokio::sync::Mutex<()>,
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
            manifest_registration: RwLock::new(ManifestRegistration::NeverRegistered),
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

    /// 清单是否已向当前 Hub 权威实例成功注册（权威实例切换后立即返回 `false`）。
    pub fn is_manifest_registered(&self) -> bool {
        let current = self.authorizer.authority_id();
        match &*self.manifest_registration.read() {
            ManifestRegistration::Registered(reg) => {
                !is_authority_switched(reg.as_deref(), current.as_deref())
            }
            ManifestRegistration::NeverRegistered | ManifestRegistration::Invalidated => false,
        }
    }

    /// 返回当前已确认接受清单的 Hub 权威实例标识（未注册或已失效时返回 `None`）。
    pub fn registered_authority_id(&self) -> Option<String> {
        if !self.is_manifest_registered() {
            return None;
        }
        match &*self.manifest_registration.read() {
            ManifestRegistration::Registered(id) => id.clone(),
            _ => None,
        }
    }

    /// 曾注册过清单且当前权威实例已切换导致失效时返回 `true`，供同步路径自动触发恢复。
    #[cfg(feature = "mesh")]
    pub(super) fn should_reregister_manifest(&self) -> bool {
        let current = self.authorizer.authority_id();
        match &*self.manifest_registration.read() {
            ManifestRegistration::Invalidated => true,
            ManifestRegistration::Registered(reg) => {
                is_authority_switched(reg.as_deref(), current.as_deref())
            }
            ManifestRegistration::NeverRegistered => false,
        }
    }

    /// 收到 Hub 权威实例标识时对账清单注册状态：实例切换则立即置为失效，旧回执缺标识时补齐。
    pub(super) fn reconcile_manifest_authority(&self, incoming_auth: Option<&str>) {
        let Some(incoming) = normalize_authority_id(incoming_auth) else {
            return;
        };
        let mut guard = self.manifest_registration.write();
        match &mut *guard {
            ManifestRegistration::NeverRegistered | ManifestRegistration::Invalidated => {}
            ManifestRegistration::Registered(None) => {
                *guard = ManifestRegistration::Registered(Some(incoming.to_owned()));
            }
            ManifestRegistration::Registered(Some(registered)) => {
                if registered.as_str() != incoming {
                    *guard = ManifestRegistration::Invalidated;
                }
            }
        }
    }

    /// 记录清单已由指定 Hub 权威实例接受（若与当前本地已切换的权威实例冲突则保持失效，防止迟到回执污染）。
    pub fn mark_manifest_registered(&self, ack_authority: Option<&str>) {
        let norm_ack = normalize_authority_id(ack_authority);
        let current = self.authorizer.authority_id();
        let mut guard = self.manifest_registration.write();
        if is_authority_switched(norm_ack, current.as_deref()) {
            // 防止迟到的旧 Hub 回执覆盖刚切换到新 Hub 的失效标记。
            *guard = ManifestRegistration::Invalidated;
            return;
        }
        let recorded = norm_ack.or(current.as_deref()).map(str::to_owned);
        *guard = ManifestRegistration::Registered(recorded);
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
            self.reconcile_manifest_authority(incoming_auth);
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
