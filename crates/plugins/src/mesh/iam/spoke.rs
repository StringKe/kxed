use crate::mesh::client::MeshClient;
use crate::mesh::handlers::MeshHandlers;
use crate::mesh::iam::error::IamError;
use crate::mesh::iam::store::validate_non_empty;
use crate::mesh::iam::types::{
    AccessibleApp, AppManifest, IamInvalidation, RegisterAppAck, ResolveAccessRequest,
    ResolvedAccess, DEFAULT_TENANT_ID, WILDCARD_APP_SLUG,
};
use crate::mesh::iam::{
    DEFAULT_CACHE_TTL, DEFAULT_MAX_CACHE_ENTRIES, RPC_REGISTER_APP, RPC_RESOLVE_ACCESS,
    TOPIC_INVALIDATE,
};
use crate::mesh::types::MeshCaller;
use moka::future::Cache;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

const REGISTER_POLL_UNREGISTERED: Duration = Duration::from_millis(50);
const REGISTER_POLL_REGISTERED: Duration = Duration::from_millis(500);

type CacheKey = (String, String);

struct SpokeInner {
    hub_peer: String,
    manifest: AppManifest,
    cache_ttl: Duration,
    max_cache_entries: u64,
    cache: Cache<CacheKey, ResolvedAccess>,
}

/// 跨应用统一身份与 RBAC 子站（Spoke）运行时句柄，内置本地 Moka 缓存与推送驱逐。
#[derive(Clone)]
pub struct MeshIamSpoke {
    inner: Arc<SpokeInner>,
}

impl MeshIamSpoke {
    /// 构造子站句柄（默认缓存 TTL 60 秒、最大容量 10,000 条）。
    pub fn new(hub_peer: impl Into<String>, manifest: AppManifest) -> Self {
        Self::build_inner(
            hub_peer.into(),
            manifest,
            DEFAULT_CACHE_TTL,
            DEFAULT_MAX_CACHE_ENTRIES,
        )
    }

    fn build_inner(
        hub_peer: String,
        manifest: AppManifest,
        cache_ttl: Duration,
        max_cache_entries: u64,
    ) -> Self {
        let ttl = if cache_ttl.is_zero() {
            DEFAULT_CACHE_TTL
        } else {
            cache_ttl
        };
        let capacity = max_cache_entries.max(1);
        let cache = Cache::builder()
            .time_to_live(ttl)
            .max_capacity(capacity)
            .support_invalidation_closures()
            .build();
        Self {
            inner: Arc::new(SpokeInner {
                hub_peer,
                manifest,
                cache_ttl: ttl,
                max_cache_entries: capacity,
                cache,
            }),
        }
    }

    /// 覆盖本地权限缓存的 TTL（默认 60 秒）。
    #[must_use]
    pub fn with_cache_ttl(self, ttl: Duration) -> Self {
        Self::build_inner(
            self.inner.hub_peer.clone(),
            self.inner.manifest.clone(),
            ttl,
            self.inner.max_cache_entries,
        )
    }

    /// 覆盖本地权限缓存的最大条目数（默认 10,000）。
    #[must_use]
    pub fn with_max_cache_entries(self, max_entries: u64) -> Self {
        Self::build_inner(
            self.inner.hub_peer.clone(),
            self.inner.manifest.clone(),
            self.inner.cache_ttl,
            max_entries,
        )
    }

    /// 用 `[mesh.iam].admin_url` 等外部配置覆盖应用清单中的 `admin_url`。
    #[must_use]
    pub fn with_admin_url(self, admin_url: impl Into<String>) -> Self {
        let mut manifest = self.inner.manifest.clone();
        manifest.admin_url = admin_url.into();
        Self::build_inner(
            self.inner.hub_peer.clone(),
            manifest,
            self.inner.cache_ttl,
            self.inner.max_cache_entries,
        )
    }

    /// 返回总台（Hub）在 Mesh 中的对端 `slug`。
    pub fn hub_peer(&self) -> &str {
        &self.inner.hub_peer
    }

    /// 返回本子站的应用清单与权限字典。
    pub fn manifest(&self) -> &AppManifest {
        &self.inner.manifest
    }

    /// 返回本子站的 `app_slug`。
    pub fn app_slug(&self) -> &str {
        &self.inner.manifest.app_slug
    }

    #[cfg(test)]
    pub(crate) async fn seed_cache_for_test(
        &self,
        user_id: &str,
        tenant_id: &str,
        access: ResolvedAccess,
    ) {
        self.inner
            .cache
            .insert((user_id.to_owned(), tenant_id.to_owned()), access)
            .await;
    }

    /// 返回本地权限缓存 TTL。
    pub fn cache_ttl(&self) -> Duration {
        self.inner.cache_ttl
    }

    /// 返回本地权限缓存最大容量。
    pub fn max_cache_entries(&self) -> u64 {
        self.inner.max_cache_entries
    }

    /// 主动向总台（Hub）注册本子站的 [`AppManifest`] 与权限字典。
    pub async fn register_with_hub(&self, mesh: &MeshClient) -> Result<(), IamError> {
        let _ack: RegisterAppAck = mesh
            .peer(&self.inner.hub_peer)
            .call(RPC_REGISTER_APP, &self.inner.manifest)
            .await?;
        Ok(())
    }

    /// 单组织默认入口：解析主体在默认组织（`"default"`）下对本应用的访问权限。
    pub async fn resolve(
        &self,
        mesh: &MeshClient,
        user_id: &str,
    ) -> Result<ResolvedAccess, IamError> {
        self.resolve_in_tenant(mesh, user_id, DEFAULT_TENANT_ID)
            .await
    }

    /// 解析主体在指定租户下对本应用的访问权限；命中本地缓存零网络开销，未命中走 Mesh RPC 拉取并缓存。
    pub async fn resolve_in_tenant(
        &self,
        mesh: &MeshClient,
        user_id: &str,
        tenant_id: &str,
    ) -> Result<ResolvedAccess, IamError> {
        validate_non_empty("user_id", user_id)?;
        validate_non_empty("tenant_id", tenant_id)?;
        let key = (user_id.to_owned(), tenant_id.to_owned());
        if let Some(cached) = self.inner.cache.get(&key).await {
            return Ok(cached);
        }
        let req = ResolveAccessRequest {
            user_id: key.0.clone(),
            tenant_id: key.1.clone(),
            app_slug: self.inner.manifest.app_slug.clone(),
        };
        let resolved: ResolvedAccess = mesh
            .peer(&self.inner.hub_peer)
            .call(RPC_RESOLVE_ACCESS, &req)
            .await?;
        self.inner.cache.insert(key, resolved.clone()).await;
        Ok(resolved)
    }

    /// 单组织默认入口：返回主体在默认组织（`"default"`）下可进入的全部应用列表。
    pub async fn accessible_apps(
        &self,
        mesh: &MeshClient,
        user_id: &str,
    ) -> Result<Vec<AccessibleApp>, IamError> {
        self.accessible_apps_in_tenant(mesh, user_id, DEFAULT_TENANT_ID)
            .await
    }

    /// 返回主体在指定租户下可进入的全部应用列表（复用本地缓存）。
    pub async fn accessible_apps_in_tenant(
        &self,
        mesh: &MeshClient,
        user_id: &str,
        tenant_id: &str,
    ) -> Result<Vec<AccessibleApp>, IamError> {
        Ok(self
            .resolve_in_tenant(mesh, user_id, tenant_id)
            .await?
            .accessible_apps)
    }

    /// 根据 [`IamInvalidation`] 精准驱逐本子站本地缓存（支持按 `(user_id, tenant_id)`、按 `user_id` 或全量驱逐）。
    pub async fn invalidate_local(&self, invalidation: &IamInvalidation) {
        if let Some(target_slug) = &invalidation.app_slug {
            if target_slug != WILDCARD_APP_SLUG && target_slug != &self.inner.manifest.app_slug {
                return;
            }
        }
        match (&invalidation.user_id, &invalidation.tenant_id) {
            (Some(user_id), Some(tenant_id)) => {
                self.inner
                    .cache
                    .invalidate(&(user_id.clone(), tenant_id.clone()))
                    .await;
            }
            (Some(user_id), None) => {
                let target_user = user_id.clone();
                if let Err(err) = self
                    .inner
                    .cache
                    .invalidate_entries_if(move |key, _| key.0 == target_user)
                {
                    tracing::warn!(
                        error = %err,
                        reason = %invalidation.reason,
                        "mesh iam predicate invalidation failed, falling back to invalidate_all"
                    );
                    self.inner.cache.invalidate_all();
                }
            }
            (None, Some(tenant_id)) => {
                let target_tenant = tenant_id.clone();
                if let Err(err) = self
                    .inner
                    .cache
                    .invalidate_entries_if(move |key, _| key.1 == target_tenant)
                {
                    tracing::warn!(
                        error = %err,
                        reason = %invalidation.reason,
                        "mesh iam tenant invalidation failed, falling back to invalidate_all"
                    );
                    self.inner.cache.invalidate_all();
                }
            }
            (None, None) => {
                self.inner.cache.invalidate_all();
            }
        }
        self.inner.cache.run_pending_tasks().await;
    }

    pub(crate) fn install_handlers(&self, handlers: &mut MeshHandlers) {
        let spoke = self.clone();
        handlers.insert_notify(
            TOPIC_INVALIDATE,
            move |_caller: MeshCaller, invalidation: IamInvalidation| {
                let spoke = spoke.clone();
                async move {
                    spoke.invalidate_local(&invalidation).await;
                    Ok(())
                }
            },
        );
    }

    pub(crate) async fn run_auto_register(self, mesh: MeshClient, stop: CancellationToken) {
        let mut registered_instances = BTreeSet::new();
        while !stop.is_cancelled() {
            let current_instances: BTreeSet<String> = mesh
                .peers()
                .into_iter()
                .filter(|peer| peer.slug == self.inner.hub_peer && !peer.draining)
                .map(|peer| peer.instance_id)
                .collect();

            if current_instances.is_empty() {
                registered_instances.clear();
            } else if current_instances != registered_instances {
                match self.register_with_hub(&mesh).await {
                    Ok(()) => {
                        registered_instances = current_instances;
                        tracing::debug!(
                            app_slug = %self.inner.manifest.app_slug,
                            hub_peer = %self.inner.hub_peer,
                            "mesh iam spoke registered with hub"
                        );
                    }
                    Err(err) => {
                        tracing::debug!(
                            app_slug = %self.inner.manifest.app_slug,
                            hub_peer = %self.inner.hub_peer,
                            error = %err,
                            "mesh iam spoke registration retry pending"
                        );
                    }
                }
            }

            let wait = if registered_instances.is_empty() {
                REGISTER_POLL_UNREGISTERED
            } else {
                REGISTER_POLL_REGISTERED
            };
            tokio::select! {
                () = stop.cancelled() => return,
                () = tokio::time::sleep(wait) => {}
            }
        }
    }
}
