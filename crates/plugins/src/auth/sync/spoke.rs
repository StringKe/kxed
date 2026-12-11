use super::{AppAuthzManifest, AuthzDeltaSnapshot};
#[cfg(feature = "mesh")]
use super::{
    AuthzInvalidationEvent, PullDeltaRequest, PullDeltaWire, RegisterManifestAck,
    MESH_METHOD_PULL_DELTA, MESH_METHOD_REGISTER_MANIFEST, MESH_TOPIC_INVALIDATE,
};
use crate::auth::engine::{CedarAuthorizer, StoreDelta};
use kxed_core::auth::AuthzError;
#[cfg(feature = "mesh")]
use parking_lot::RwLock;
use std::sync::Arc;

/// Spoke 侧同步适配器：应用来自 Hub 的全量/增量快照并原子刷新本地 `EntityStore` 与 `CedarAuthorizer`。
pub struct AuthSyncSpoke {
    manifest: AppAuthzManifest,
    authorizer: Arc<CedarAuthorizer>,
    hub_peer: String,
    #[cfg(feature = "mesh")]
    mesh: RwLock<Option<crate::mesh::MeshClient>>,
}

impl AuthSyncSpoke {
    pub fn new(manifest: AppAuthzManifest, authorizer: Arc<CedarAuthorizer>) -> Self {
        Self {
            manifest,
            authorizer,
            hub_peer: "hub".to_owned(),
            #[cfg(feature = "mesh")]
            mesh: RwLock::new(None),
        }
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

    /// 绑定 Mesh 客户端，用于向 Hub 上报清单与拉取增量快照。
    #[cfg(feature = "mesh")]
    pub fn attach_mesh(&self, mesh: crate::mesh::MeshClient) {
        *self.mesh.write() = Some(mesh);
    }

    #[cfg(feature = "mesh")]
    pub fn has_mesh(&self) -> bool {
        self.mesh.read().is_some()
    }

    /// 将 Hub 推送或拉取到的 [`AuthzDeltaSnapshot`] 原子应用到本地 `EntityStore` 与 `CedarAuthorizer`。
    pub async fn apply_delta(&self, delta: &AuthzDeltaSnapshot) -> Result<(), AuthzError> {
        let store_rev = self.authorizer.store().authoritative_revision().await?;
        let authz_rev = self.authorizer.revision();
        if delta.revision <= authz_rev && delta.revision <= store_rev {
            return Ok(());
        }

        let prepared = if !delta.policies.is_empty() {
            let mut combined = String::new();
            for p in &delta.policies {
                if p.enabled {
                    combined.push_str(&p.source);
                    combined.push('\n');
                }
            }
            Some(
                self.authorizer
                    .prepare_policies(&combined, delta.revision)?,
            )
        } else {
            None
        };

        let _snapshot_guard = self.authorizer.write_snapshot_guard().await;
        let store_rev = self.authorizer.store().authoritative_revision().await?;
        let authz_rev = self.authorizer.revision();
        if delta.revision <= authz_rev && delta.revision <= store_rev {
            return Ok(());
        }

        let store_delta = StoreDelta::from(delta);
        self.authorizer.store().apply_delta(&store_delta).await?;

        if let Some(prepared) = prepared {
            self.authorizer.publish_prepared_policies(prepared);
        } else {
            self.authorizer.advance_revision(delta.revision);
        }
        Ok(())
    }

    /// 经由 Mesh 向 Hub 上报本应用的 [`AppAuthzManifest`]。
    #[cfg(feature = "mesh")]
    pub async fn register_manifest_via_mesh(&self) -> Result<RegisterManifestAck, AuthzError> {
        let mesh = self.mesh.read().clone().ok_or_else(|| {
            AuthzError::Unavailable("auth::sync spoke mesh client is not attached".to_owned())
        })?;
        mesh.peer(&self.hub_peer)
            .call(MESH_METHOD_REGISTER_MANIFEST, &self.manifest)
            .await
            .map_err(|err| {
                AuthzError::Unavailable(format!("register manifest via mesh failed: {err}"))
            })
    }

    /// 经由 Mesh 向 Hub 拉取最新全量/增量快照并应用到本地引擎；返回是否有新版本被应用。
    #[cfg(feature = "mesh")]
    pub async fn sync_once_via_mesh(&self) -> Result<bool, AuthzError> {
        let mesh = self.mesh.read().clone().ok_or_else(|| {
            AuthzError::Unavailable("auth::sync spoke mesh client is not attached".to_owned())
        })?;
        let since_revision = self
            .authorizer
            .revision()
            .min(self.authorizer.store().authoritative_revision().await?);
        let wire: PullDeltaWire = mesh
            .peer(&self.hub_peer)
            .call(MESH_METHOD_PULL_DELTA, &PullDeltaRequest { since_revision })
            .await
            .map_err(|err| AuthzError::Unavailable(format!("pull delta via mesh failed: {err}")))?;
        let delta: AuthzDeltaSnapshot = serde_json::from_str(&wire.payload_json)
            .map_err(|err| AuthzError::Internal(format!("deserialize delta wire failed: {err}")))?;
        if delta.revision <= since_revision {
            return Ok(false);
        }
        self.apply_delta(&delta).await?;
        Ok(true)
    }

    /// 在 `MeshHandlerRegistrar` 上自动注册 Spoke 侧 `invalidate` 通知处理器，收到失效事件后立即拉取增量。
    #[cfg(feature = "mesh")]
    pub(crate) fn install_mesh_handlers(
        spoke: &Arc<Self>,
        registrar: &crate::mesh::plugin::MeshHandlerRegistrar,
    ) {
        let spoke_inv = Arc::clone(spoke);
        registrar.register_notify(
            MESH_TOPIC_INVALIDATE,
            move |_caller, event: AuthzInvalidationEvent| {
                let spoke = Arc::clone(&spoke_inv);
                async move {
                    let store_rev = spoke
                        .authorizer
                        .store()
                        .authoritative_revision()
                        .await
                        .map_err(kxed_core::AppErr::from)?;
                    if event.revision > spoke.authorizer.revision().min(store_rev) {
                        spoke
                            .sync_once_via_mesh()
                            .await
                            .map_err(kxed_core::AppErr::from)?;
                    }
                    Ok(())
                }
            },
        );
    }
}
