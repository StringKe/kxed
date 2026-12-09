//! `plugins::auth::sync`：可选 Mesh 分布式同步适配器（仅在启用 Mesh 时激活）。
//!
//! 替代原 `plugins::mesh::iam`，不承担任何独立授权判定或 `QuadPolicy` 逻辑，
//! 仅负责：
//! 1. Spoke 向 Hub 上报 [`AppAuthzManifest`]（应用标识、Schema 片段、动作清单、构建版本）；
//! 2. Hub 向 Spoke 下发全量与增量实体/边/策略快照（带单调递增 `revision`）；
//! 3. 授权变更后的版本化失效广播与 Spoke 本地 `EntityStore` + `CedarAuthorizer` 原子热刷新。

use crate::auth::engine::{
    now_utc_us, CedarAuthorizer, StoreDelta, StoredEdge, StoredEntity, StoredPolicy,
};
use kxed_core::auth::{AuthzError, EntityUid, SchemaFragment};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Mesh 同步模式（对应 `[auth.sync] mode`）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthSyncMode {
    /// 单机模式：不启用 Mesh 同步。
    #[default]
    Standalone,
    /// Hub 权威节点：接收 Spoke 清单、下发增量快照并广播失效事件。
    Hub,
    /// Spoke 从节点：启动上报清单、拉取增量快照并监听失效广播。
    Spoke,
}

/// `[auth.sync]` 同步子配置。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct AuthSyncConfig {
    #[serde(default)]
    pub mode: AuthSyncMode,
    /// Spoke 指向 Hub 的 Mesh peer 名称（默认 `"hub"`）。
    #[serde(default)]
    pub hub_peer: Option<String>,
    /// 兜底版本对账周期（秒，默认 30）。
    #[serde(default = "default_reconcile_interval_secs")]
    pub reconcile_interval_secs: u64,
}

fn default_reconcile_interval_secs() -> u64 {
    30
}

/// Spoke 在 [`AppAuthzManifest`] 中声明的角色模板，供 Hub 持久化、展示与自动建角色。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoleTemplateManifest {
    pub role_key: String,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub actions: Vec<String>,
    #[serde(default)]
    pub inherits: Vec<String>,
    #[serde(default)]
    pub renamed_from: Option<String>,
}

/// Spoke 启动时上报给 Hub 的应用授权自声明清单。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppAuthzManifest {
    pub app_slug: String,
    pub build_version: String,
    pub schema_fragment: SchemaFragment,
    pub action_ids: Vec<String>,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub admin_url: Option<String>,
    #[serde(default)]
    pub role_templates: Vec<RoleTemplateManifest>,
}

/// 持久化 [`AppAuthzManifest`] 在 `EntityStore` 中的实体类型名（存放于 `metadata_json`，不参与 Cedar 求值）。
pub const MANIFEST_ENTITY_TYPE: &str = "AppAuthzManifest";

/// Spoke 上报清单的 Hub 确认回执。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegisterManifestAck {
    pub accepted: bool,
    pub revision: u64,
}

/// Spoke 拉取增量快照的 RPC 请求体。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullDeltaRequest {
    pub since_revision: u64,
}

/// Mesh RPC 传输层封装（`AttrValue` 使用 `#[serde(untagged)]`，经 JSON 字符串封装以兼容 Postcard 编码）。
#[cfg(feature = "mesh")]
#[derive(Clone, Debug, Serialize, Deserialize)]
struct PullDeltaWire {
    payload_json: String,
}

/// Hub 下发给 Spoke 的全量或增量同步快照。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthzDeltaSnapshot {
    pub revision: u64,
    #[serde(default)]
    pub is_full: bool,
    pub entities: Vec<StoredEntity>,
    pub edges: Vec<StoredEdge>,
    pub policies: Vec<StoredPolicy>,
    #[serde(default)]
    pub deleted_entities: Vec<EntityUid>,
    #[serde(default)]
    pub deleted_edges: Vec<(EntityUid, EntityUid)>,
}

impl From<StoreDelta> for AuthzDeltaSnapshot {
    fn from(delta: StoreDelta) -> Self {
        Self {
            revision: delta.revision,
            is_full: delta.is_full,
            entities: delta.entities,
            edges: delta.edges,
            policies: delta.policies,
            deleted_entities: delta.deleted_entities,
            deleted_edges: delta.deleted_edges,
        }
    }
}

impl From<&AuthzDeltaSnapshot> for StoreDelta {
    fn from(delta: &AuthzDeltaSnapshot) -> Self {
        Self {
            revision: delta.revision,
            is_full: delta.is_full,
            entities: delta.entities.clone(),
            edges: delta.edges.clone(),
            policies: delta.policies.clone(),
            deleted_entities: delta.deleted_entities.clone(),
            deleted_edges: delta.deleted_edges.clone(),
        }
    }
}

/// Hub 广播的版本化失效通知。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthzInvalidationEvent {
    pub revision: u64,
    pub affected_entities: Vec<EntityUid>,
    pub policy_changed: bool,
}

/// Mesh 同步 RPC 方法名与通知主题常量。
pub const MESH_METHOD_REGISTER_MANIFEST: &str = "auth.sync.register_manifest";
pub const MESH_METHOD_PULL_DELTA: &str = "auth.sync.pull_delta";
pub const MESH_TOPIC_INVALIDATE: &str = "auth.sync.invalidate";

/// Hub 侧同步协调器：维护已注册 Spoke 清单并生成全量/增量快照与失效事件。
pub struct AuthSyncHub {
    manifests: RwLock<BTreeMap<String, AppAuthzManifest>>,
    authorizer: Arc<CedarAuthorizer>,
    #[cfg(feature = "mesh")]
    mesh: RwLock<Option<crate::mesh::MeshClient>>,
}

impl AuthSyncHub {
    pub fn new(authorizer: Arc<CedarAuthorizer>) -> Self {
        Self {
            manifests: RwLock::new(BTreeMap::new()),
            authorizer,
            #[cfg(feature = "mesh")]
            mesh: RwLock::new(None),
        }
    }

    pub fn authorizer(&self) -> &Arc<CedarAuthorizer> {
        &self.authorizer
    }

    /// 绑定 Mesh 客户端，用于广播版本化失效通知。
    #[cfg(feature = "mesh")]
    pub fn attach_mesh(&self, mesh: crate::mesh::MeshClient) {
        *self.mesh.write() = Some(mesh);
    }

    /// 登记或更新 Spoke 上报的 [`AppAuthzManifest`]（内存缓存）。
    pub fn register_manifest(&self, manifest: AppAuthzManifest) {
        self.manifests
            .write()
            .insert(manifest.app_slug.clone(), manifest);
    }

    /// 登记并将 [`AppAuthzManifest`] 持久化到 `EntityStore`（存于 `metadata_json`，不污染 Cedar 求值属性）。
    pub async fn register_manifest_persisted(
        &self,
        manifest: AppAuthzManifest,
        actor: &kxed_core::audit::Actor,
        reason: &str,
    ) -> Result<(), AuthzError> {
        let uid = EntityUid::new(MANIFEST_ENTITY_TYPE, manifest.app_slug.clone())?;
        let meta = serde_json::to_value(&manifest)
            .map_err(|err| AuthzError::Internal(format!("serialize manifest: {err}")))?;
        let entity = StoredEntity::new(uid).with_metadata_json(meta);
        self.authorizer
            .store()
            .upsert_entity(entity, actor, reason)
            .await?;
        self.register_manifest(manifest);
        Ok(())
    }

    /// 从 `EntityStore` 恢复全部已持久化的 [`AppAuthzManifest`] 并刷新内存缓存。
    pub async fn load_persisted_manifests(&self) -> Result<Vec<AppAuthzManifest>, AuthzError> {
        let entities = self
            .authorizer
            .store()
            .list_entities_by_type(MANIFEST_ENTITY_TYPE)
            .await?;
        let mut out = Vec::with_capacity(entities.len());
        let mut guard = self.manifests.write();
        for entity in entities {
            if let Ok(manifest) = serde_json::from_str::<AppAuthzManifest>(&entity.metadata_json) {
                guard.insert(manifest.app_slug.clone(), manifest.clone());
                out.push(manifest);
            }
        }
        Ok(out)
    }

    /// 列出全部已上报的 Spoke 清单。
    pub fn manifests(&self) -> Vec<AppAuthzManifest> {
        self.manifests.read().values().cloned().collect()
    }

    /// 构造带当前权威版本号的失效事件，供 Mesh 广播给全部 Spoke。
    pub async fn build_invalidation(
        &self,
        affected_entities: Vec<EntityUid>,
        policy_changed: bool,
    ) -> Result<AuthzInvalidationEvent, AuthzError> {
        let revision = self.authorizer.store().current_revision().await?;
        Ok(AuthzInvalidationEvent {
            revision,
            affected_entities,
            policy_changed,
        })
    }

    /// 拉取大于 `since_revision` 的全量（`since_revision == 0`）或增量实体/边/策略快照。
    pub async fn export_delta(&self, since_revision: u64) -> Result<AuthzDeltaSnapshot, AuthzError> {
        let delta = self
            .authorizer
            .store()
            .export_delta(since_revision, now_utc_us())
            .await?;
        Ok(AuthzDeltaSnapshot::from(delta))
    }

    /// 经由 Mesh 向全部在线 Spoke 对端广播 [`AuthzInvalidationEvent`]，返回成功投递的对端数量。
    #[cfg(feature = "mesh")]
    pub async fn broadcast_invalidation(&self, event: &AuthzInvalidationEvent) -> usize {
        let mesh = self.mesh.read().clone();
        let Some(mesh) = mesh else {
            return 0;
        };
        let mut peer_slugs: std::collections::BTreeSet<String> = mesh
            .peers()
            .into_iter()
            .map(|p| p.slug)
            .collect();
        for slug in self.manifests.read().keys() {
            peer_slugs.insert(slug.clone());
        }
        let mut delivered = 0usize;
        for slug in peer_slugs {
            match mesh.peer(&slug).notify(MESH_TOPIC_INVALIDATE, event).await {
                Ok(()) => delivered += 1,
                Err(err) => {
                    tracing::warn!(
                        target: "kxed::auth::sync",
                        peer = %slug,
                        revision = event.revision,
                        error = %err,
                        "failed to broadcast authz invalidation to peer"
                    );
                }
            }
        }
        delivered
    }

    /// 在 `MeshHandlerRegistrar` 上自动注册 Hub 侧 `register_manifest` 与 `pull_delta` RPC 处理器。
    #[cfg(feature = "mesh")]
    pub(crate) fn install_mesh_handlers(
        hub: &Arc<Self>,
        registrar: &crate::mesh::plugin::MeshHandlerRegistrar,
    ) {
        let hub_reg = Arc::clone(hub);
        registrar.register_call(
            MESH_METHOD_REGISTER_MANIFEST,
            move |_caller, manifest: AppAuthzManifest| {
                let hub = Arc::clone(&hub_reg);
                async move {
                    hub.register_manifest_persisted(
                        manifest,
                        &kxed_core::audit::Actor::system(),
                        "mesh spoke manifest registration",
                    )
                    .await
                    .map_err(kxed_core::AppErr::from)?;
                    let revision = hub
                        .authorizer
                        .store()
                        .current_revision()
                        .await
                        .map_err(kxed_core::AppErr::from)?;
                    Ok(RegisterManifestAck {
                        accepted: true,
                        revision,
                    })
                }
            },
        );

        let hub_pull = Arc::clone(hub);
        registrar.register_call(
            MESH_METHOD_PULL_DELTA,
            move |_caller, req: PullDeltaRequest| {
                let hub = Arc::clone(&hub_pull);
                async move {
                    let delta = hub
                        .export_delta(req.since_revision)
                        .await
                        .map_err(kxed_core::AppErr::from)?;
                    let payload_json = serde_json::to_string(&delta).map_err(|err| {
                        kxed_core::AppErr::from(AuthzError::Internal(format!(
                            "serialize delta wire failed: {err}"
                        )))
                    })?;
                    Ok(PullDeltaWire { payload_json })
                }
            },
        );
    }
}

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
        let store_rev = self.authorizer.store().current_revision().await?;
        let authz_rev = self.authorizer.revision();
        if delta.revision <= authz_rev && delta.revision <= store_rev {
            return Ok(());
        }

        let store_delta = StoreDelta::from(delta);
        self.authorizer.store().apply_delta(&store_delta).await?;

        if !delta.policies.is_empty() {
            let mut combined = String::new();
            for p in &delta.policies {
                if p.enabled {
                    combined.push_str(&p.source);
                    combined.push('\n');
                }
            }
            self.authorizer.reload_policies(&combined, delta.revision)?;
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
            .map_err(|err| AuthzError::Unavailable(format!("register manifest via mesh failed: {err}")))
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
            .min(self.authorizer.store().current_revision().await?);
        let wire: PullDeltaWire = mesh
            .peer(&self.hub_peer)
            .call(MESH_METHOD_PULL_DELTA, &PullDeltaRequest { since_revision })
            .await
            .map_err(|err| AuthzError::Unavailable(format!("pull delta via mesh failed: {err}")))?;
        let delta: AuthzDeltaSnapshot = serde_json::from_str(&wire.payload_json).map_err(|err| {
            AuthzError::Internal(format!("deserialize delta wire failed: {err}"))
        })?;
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
                    if event.revision > spoke.authorizer.revision() {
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
