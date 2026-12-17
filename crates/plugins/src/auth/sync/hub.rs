#[cfg(feature = "mesh")]
use super::MESH_TOPIC_INVALIDATE;
use super::{
    AppAuthzManifest, AppRoleManifestMaterializer, AuthzDeltaSnapshot, AuthzInvalidationEvent,
    HubPatVerifier, ManifestMaterializer, ManifestStatusResponse,
};
use crate::auth::engine::{now_utc_us, CedarAuthorizer, StoredManifest};
use kxed_core::auth::{AuthzError, EntityUid};
use parking_lot::RwLock;
use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, OnceLock};

type ManifestObserver = Arc<dyn Fn(&AppAuthzManifest) + Send + Sync>;

/// Hub 侧同步协调器：维护已注册 Spoke 清单并生成全量/增量快照与失效事件。
pub struct AuthSyncHub {
    manifests: RwLock<BTreeMap<String, AppAuthzManifest>>,
    pub(super) authorizer: Arc<CedarAuthorizer>,
    materializer: RwLock<Option<Arc<dyn ManifestMaterializer>>>,
    pub(super) pat_verifier: RwLock<Option<Arc<dyn HubPatVerifier>>>,
    pub(super) allowed_peers: RwLock<Option<Vec<String>>>,
    observers: RwLock<Vec<ManifestObserver>>,
    materialize_lock: tokio::sync::Mutex<()>,
    fallback_authority_id: OnceLock<String>,
    #[cfg(feature = "mesh")]
    mesh: RwLock<Option<crate::mesh::MeshClient>>,
}

impl AuthSyncHub {
    pub fn new(authorizer: Arc<CedarAuthorizer>) -> Self {
        Self {
            manifests: RwLock::new(BTreeMap::new()),
            authorizer,
            materializer: RwLock::new(None),
            pat_verifier: RwLock::new(None),
            allowed_peers: RwLock::new(None),
            observers: RwLock::new(Vec::new()),
            materialize_lock: tokio::sync::Mutex::new(()),
            fallback_authority_id: OnceLock::new(),
            #[cfg(feature = "mesh")]
            mesh: RwLock::new(None),
        }
    }

    /// 构造期绑定远程 PAT 验签器（未绑定时 `auth.sync.verify_pat` 默认 fail-closed 返回 503）。
    #[must_use]
    pub fn with_pat_verifier(self, verifier: Arc<dyn HubPatVerifier>) -> Self {
        *self.pat_verifier.write() = Some(verifier);
        self
    }

    /// 运行期设置或清除远程 PAT 验签器。
    pub fn set_pat_verifier(&self, verifier: Option<Arc<dyn HubPatVerifier>>) {
        *self.pat_verifier.write() = verifier;
    }

    /// 构造期限定允许调用 Hub 同步与 PAT 验签接口的已验签 Mesh peer 白名单（空列表 fail-closed 拒绝全部对端）。
    #[must_use]
    pub fn with_allowed_peers<I, S>(self, peers: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let list = peers.into_iter().map(Into::into).collect();
        *self.allowed_peers.write() = Some(list);
        self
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
    pub fn on_manifest_updated(
        &self,
        observer: impl Fn(&AppAuthzManifest) + Send + Sync + 'static,
    ) {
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

    /// 登记并将 [`AppAuthzManifest`] 持久化到专用清单存储（不混入 `kxed_auth_entities` 也不进入同步快照）；
    /// 若已配置 [`ManifestMaterializer`]，将在入库时同步物化目标实体与 Cedar 策略模板并触发观察者。
    pub async fn register_manifest_persisted(
        &self,
        manifest: AppAuthzManifest,
        actor: &kxed_core::audit::Actor,
        reason: &str,
    ) -> Result<(), AuthzError> {
        let digest = manifest.digest();
        let manifest_json = serde_json::to_string(&manifest)
            .map_err(|err| AuthzError::Internal(format!("serialize manifest: {err}")))?;
        let stored = StoredManifest {
            app_slug: manifest.app_slug.clone(),
            build_version: manifest.build_version.clone(),
            digest,
            manifest_json,
            revision: 0,
            updated_at: now_utc_us(),
        };
        let materializer = self.materializer.read().clone();
        if let Some(materializer) = materializer {
            let _guard = self.materialize_lock.lock().await;
            materializer
                .materialize(
                    self.authorizer.store().as_ref(),
                    &manifest,
                    None,
                    actor,
                    reason,
                )
                .await?;
            self.authorizer
                .store()
                .put_manifest(stored, actor, reason)
                .await?;
        } else {
            self.authorizer
                .store()
                .put_manifest(stored, actor, reason)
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
                .materialize(
                    self.authorizer.store().as_ref(),
                    manifest,
                    None,
                    actor,
                    reason,
                )
                .await?;
        }
        Ok(manifests.len())
    }

    /// 从专用清单存储恢复全部已持久化的 [`AppAuthzManifest`] 并刷新内存缓存。
    pub async fn load_persisted_manifests(&self) -> Result<Vec<AppAuthzManifest>, AuthzError> {
        let rows = self.authorizer.store().list_manifests().await?;
        let mut out = Vec::with_capacity(rows.len());
        let mut guard = self.manifests.write();
        for row in rows {
            if let Ok(manifest) = serde_json::from_str::<AppAuthzManifest>(&row.manifest_json) {
                guard.insert(manifest.app_slug.clone(), manifest.clone());
                out.push(manifest);
            }
        }
        Ok(out)
    }

    /// 查询指定应用在 Hub 持久化清单存储中的注册状态摘要（用于对账与排障）。
    pub async fn manifest_status(
        &self,
        app_slug: &str,
    ) -> Result<ManifestStatusResponse, AuthzError> {
        let authority_id = Some(self.authority_id().await?);
        let stored = self.authorizer.store().get_manifest(app_slug).await?;
        Ok(match stored {
            Some(row) => ManifestStatusResponse {
                app_slug: row.app_slug,
                registered: true,
                build_version: Some(row.build_version),
                digest: Some(row.digest),
                revision: Some(row.revision),
                updated_at: Some(row.updated_at),
                authority_id,
            },
            None => ManifestStatusResponse {
                app_slug: app_slug.to_owned(),
                registered: false,
                build_version: None,
                digest: None,
                revision: None,
                updated_at: None,
                authority_id,
            },
        })
    }

    /// 列出全部已上报的 Spoke 清单。
    pub fn manifests(&self) -> Vec<AppAuthzManifest> {
        self.manifests.read().values().cloned().collect()
    }

    /// 读取或首次生成并持久化 Hub 权威实例标识（底层存储未重建时保持稳定，库重建即变）。
    pub async fn authority_id(&self) -> Result<String, AuthzError> {
        if let Some(id) = self.authorizer.store().authority_id().await? {
            return Ok(id);
        }
        if let Some(id) = self.fallback_authority_id.get() {
            return Ok(id.clone());
        }
        let generated = crate::auth::engine::store::generate_authority_id()?;
        Ok(self.fallback_authority_id.get_or_init(|| generated).clone())
    }

    /// 构造带当前权威实例标识与版本号的失效事件，供 Mesh 广播给全部 Spoke。
    pub async fn build_invalidation(
        &self,
        affected_entities: Vec<EntityUid>,
        policy_changed: bool,
    ) -> Result<AuthzInvalidationEvent, AuthzError> {
        let authority_id = Some(self.authority_id().await?);
        let revision = self.authorizer.store().current_revision().await?;
        Ok(AuthzInvalidationEvent {
            authority_id,
            revision,
            affected_entities,
            policy_changed,
        })
    }

    /// 拉取大于 `since_revision` 的全量（`since_revision == 0`）或增量实体/边/策略/模板链接快照。
    pub async fn export_delta(
        &self,
        since_revision: u64,
    ) -> Result<AuthzDeltaSnapshot, AuthzError> {
        self.export_delta_for_app(since_revision, None).await
    }

    /// 按可选 `app_slug` 过滤所属 Cedar 策略模板及其链接后导出快照，避免多应用间跨 Schema 干扰与冗余流量。
    pub async fn export_delta_for_app(
        &self,
        since_revision: u64,
        app_slug: Option<&str>,
    ) -> Result<AuthzDeltaSnapshot, AuthzError> {
        let delta = self
            .authorizer
            .store()
            .export_delta(since_revision, now_utc_us())
            .await?;
        let mut snapshot = AuthzDeltaSnapshot::from(delta);
        if snapshot.authority_id.is_none() {
            snapshot.authority_id = Some(self.authority_id().await?);
        }
        if let Some(slug) = app_slug {
            if !snapshot.policy_templates.is_empty() || !snapshot.template_links.is_empty() {
                let foreign_templates: HashSet<String> = self
                    .authorizer
                    .store()
                    .list_policy_templates()
                    .await?
                    .into_iter()
                    .filter(|tpl| tpl.app_slug.as_deref().is_some_and(|owner| owner != slug))
                    .map(|tpl| tpl.id)
                    .collect();
                snapshot
                    .policy_templates
                    .retain(|tpl| tpl.app_slug.as_deref().is_none_or(|owner| owner == slug));
                if !foreign_templates.is_empty() {
                    snapshot
                        .template_links
                        .retain(|link| !foreign_templates.contains(&link.template_id));
                }
            }
        }
        Ok(snapshot)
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
}
