use super::{
    AppAuthzManifest, AppRoleManifestMaterializer, AuthzDeltaSnapshot, AuthzInvalidationEvent,
    ManifestMaterializer, MANIFEST_ENTITY_TYPE,
};
#[cfg(feature = "mesh")]
use super::{
    PullDeltaRequest, RegisterManifestAck, MESH_METHOD_PULL_DELTA, MESH_METHOD_REGISTER_MANIFEST,
    MESH_TOPIC_INVALIDATE,
};
use crate::auth::engine::{now_utc_us, CedarAuthorizer, StoredEntity};
use kxed_core::auth::{AuthzError, EntityUid};
use parking_lot::RwLock;
use std::collections::BTreeMap;
use std::sync::Arc;

type ManifestObserver = Arc<dyn Fn(&AppAuthzManifest) + Send + Sync>;

/// Hub 侧同步协调器：维护已注册 Spoke 清单并生成全量/增量快照与失效事件。
pub struct AuthSyncHub {
    manifests: RwLock<BTreeMap<String, AppAuthzManifest>>,
    authorizer: Arc<CedarAuthorizer>,
    materializer: RwLock<Option<Arc<dyn ManifestMaterializer>>>,
    observers: RwLock<Vec<ManifestObserver>>,
    materialize_lock: tokio::sync::Mutex<()>,
    #[cfg(feature = "mesh")]
    mesh: RwLock<Option<crate::mesh::MeshClient>>,
}

impl AuthSyncHub {
    pub fn new(authorizer: Arc<CedarAuthorizer>) -> Self {
        Self {
            manifests: RwLock::new(BTreeMap::new()),
            authorizer,
            materializer: RwLock::new(None),
            observers: RwLock::new(Vec::new()),
            materialize_lock: tokio::sync::Mutex::new(()),
            #[cfg(feature = "mesh")]
            mesh: RwLock::new(None),
        }
    }

    /// 构造期配置清单物化器（清单入库时同事务投影为业务实体）。
    #[must_use]
    pub fn with_manifest_materializer(self, materializer: Arc<dyn ManifestMaterializer>) -> Self {
        *self.materializer.write() = Some(materializer);
        self
    }

    /// 构造期启用内置 `App` / `AppRole` 清单物化器。
    #[must_use]
    pub fn with_app_role_materialization(self) -> Self {
        self.with_manifest_materializer(Arc::new(AppRoleManifestMaterializer::default()))
    }

    /// 运行期设置或清除清单物化器。
    pub fn set_manifest_materializer(&self, materializer: Option<Arc<dyn ManifestMaterializer>>) {
        *self.materializer.write() = materializer;
    }

    /// 注册清单更新观察者（在 `register_manifest_persisted` 落库并刷新内存后回调）。
    pub fn on_manifest_updated(&self, observer: impl Fn(&AppAuthzManifest) + Send + Sync + 'static) {
        self.observers.write().push(Arc::new(observer));
    }

    fn notify_manifest_observers(&self, manifest: &AppAuthzManifest) {
        let snapshot: Vec<ManifestObserver> = self.observers.read().clone();
        for observer in snapshot {
            observer(manifest);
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

    /// 登记并将 [`AppAuthzManifest`] 持久化到 `EntityStore`（存于 `metadata_json`，不污染 Cedar 求值属性）；
    /// 若已配置 [`ManifestMaterializer`]，将在同一次原子批次中物化为目标实体并触发已注册观察者。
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
        let materializer = self.materializer.read().clone();
        if let Some(materializer) = materializer {
            let _guard = self.materialize_lock.lock().await;
            materializer
                .materialize(
                    self.authorizer.store().as_ref(),
                    &manifest,
                    Some(entity),
                    actor,
                    reason,
                )
                .await?;
        } else {
            self.authorizer
                .store()
                .upsert_entity(entity, actor, reason)
                .await?;
        }
        self.register_manifest(manifest.clone());
        self.notify_manifest_observers(&manifest);
        Ok(())
    }

    /// 从 `EntityStore` 恢复全部已持久化的 [`AppAuthzManifest`]，并在配置了 [`ManifestMaterializer`] 时逐份重放物化。
    pub async fn materialize_persisted_manifests(
        &self,
        actor: &kxed_core::audit::Actor,
        reason: &str,
    ) -> Result<usize, AuthzError> {
        let manifests = self.load_persisted_manifests().await?;
        let Some(materializer) = self.materializer.read().clone() else {
            return Ok(manifests.len());
        };
        let _guard = self.materialize_lock.lock().await;
        for manifest in &manifests {
            materializer
                .materialize(self.authorizer.store().as_ref(), manifest, None, actor, reason)
                .await?;
        }
        Ok(manifests.len())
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
    pub async fn export_delta(
        &self,
        since_revision: u64,
    ) -> Result<AuthzDeltaSnapshot, AuthzError> {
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
        let mut peer_slugs: std::collections::BTreeSet<String> =
            mesh.peers().into_iter().map(|p| p.slug).collect();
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
            move |caller, manifest: AppAuthzManifest| {
                let hub = Arc::clone(&hub_reg);
                async move {
                    if caller.peer_slug != manifest.app_slug {
                        tracing::warn!(
                            target: "kxed::auth::sync",
                            peer_slug = %caller.peer_slug,
                            manifest_app_slug = %manifest.app_slug,
                            "rejected forged auth manifest registration from mismatched mesh peer"
                        );
                        return Err(kxed_core::AppErr::new(
                            axum::http::StatusCode::FORBIDDEN,
                            format!(
                                "mesh peer `{}` is not allowed to register manifest for app `{}`",
                                caller.peer_slug, manifest.app_slug
                            ),
                        )
                        .with_code("mesh_manifest_peer_mismatch"));
                    }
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
        registrar.register_stream(
            MESH_METHOD_PULL_DELTA,
            move |_caller, req: PullDeltaRequest, stream| {
                let hub = Arc::clone(&hub_pull);
                async move {
                    let delta = hub
                        .export_delta(req.since_revision)
                        .await
                        .map_err(kxed_core::AppErr::from)?;
                    super::wire::send_snapshot(&stream, &delta)
                        .await
                        .map_err(kxed_core::AppErr::from)
                }
            },
        );
    }
}
