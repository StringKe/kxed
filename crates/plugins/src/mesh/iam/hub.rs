use crate::mesh::client::MeshClient;
use crate::mesh::error::MeshError;
use crate::mesh::handlers::MeshHandlers;
use crate::mesh::iam::error::IamError;
use crate::mesh::iam::store::{IamStore, MemoryIamStore};
use crate::mesh::iam::types::{
    AppGrant, AppManifest, IamInvalidation, RegisterAppAck, ResolveAccessRequest, ResolvedAccess,
    WILDCARD_APP_SLUG,
};
use crate::mesh::iam::{RPC_LIST_APPS, RPC_REGISTER_APP, RPC_RESOLVE_ACCESS, TOPIC_INVALIDATE};
use crate::mesh::types::MeshCaller;
use kxed_core::AppErr;
use std::collections::BTreeSet;
use std::sync::Arc;

/// 跨应用统一身份与 RBAC 总台（Hub）运行时句柄。
#[derive(Clone)]
pub struct MeshIamHub {
    store: Arc<dyn IamStore>,
}

impl MeshIamHub {
    /// 使用指定 [`IamStore`] 后端构造 Hub 实例。
    pub fn new(store: Arc<dyn IamStore>) -> Self {
        Self { store }
    }

    /// 构造基于进程内 [`MemoryIamStore`] 的 Hub 实例。
    pub fn in_memory() -> Self {
        Self::new(Arc::new(MemoryIamStore::new()))
    }

    /// 返回底层 [`IamStore`] 引用。
    pub fn store(&self) -> &Arc<dyn IamStore> {
        &self.store
    }

    /// 本地注册或更新子应用清单与权限字典。
    pub async fn register_app_local(&self, manifest: AppManifest) -> Result<(), IamError> {
        self.store.register_app(manifest).await
    }

    /// 查询所有已向总台注册的子应用清单（按 `app_slug` 排序）。
    pub async fn registered_apps(&self) -> Result<Vec<AppManifest>, IamError> {
        self.store.list_apps().await
    }

    /// 在总台本地解析主体对目标应用的最终权限与可进入应用列表。
    pub async fn resolve_local(
        &self,
        user_id: &str,
        tenant_id: &str,
        app_slug: &str,
    ) -> Result<ResolvedAccess, IamError> {
        self.store
            .resolve_access(user_id, tenant_id, app_slug)
            .await
    }

    /// 查询主体在某租户下的全部授权记录。
    pub async fn list_user_grants(
        &self,
        user_id: &str,
        tenant_id: &str,
    ) -> Result<Vec<AppGrant>, IamError> {
        self.store.list_user_grants(user_id, tenant_id).await
    }

    /// 写入或更新授权，并自动向受影响的在线子站扇出 `iam.invalidate` 缓存失效通知。
    pub async fn grant(&self, mesh: &MeshClient, grant: AppGrant) -> Result<AppGrant, IamError> {
        let saved = self.store.upsert_grant(grant).await?;
        let app_scope = if saved.app_slug == WILDCARD_APP_SLUG {
            None
        } else {
            Some(saved.app_slug.clone())
        };
        let invalidation = IamInvalidation::for_user_tenant(
            &saved.user_id,
            &saved.tenant_id,
            app_scope,
            "grant_updated",
        );
        self.broadcast_invalidation(mesh, Some(&saved.app_slug), &invalidation)
            .await;
        Ok(saved)
    }

    /// 撤销单条应用授权，并自动向受影响的在线子站扇出 `iam.invalidate` 缓存失效通知。
    pub async fn revoke(
        &self,
        mesh: &MeshClient,
        user_id: &str,
        tenant_id: &str,
        app_slug: &str,
    ) -> Result<bool, IamError> {
        let removed = self
            .store
            .revoke_grant(user_id, tenant_id, app_slug)
            .await?;
        let app_scope = if app_slug == WILDCARD_APP_SLUG {
            None
        } else {
            Some(app_slug.to_owned())
        };
        let invalidation =
            IamInvalidation::for_user_tenant(user_id, tenant_id, app_scope, "grant_revoked");
        self.broadcast_invalidation(mesh, Some(app_slug), &invalidation)
            .await;
        Ok(removed)
    }

    /// 撤销指定用户在全租户、全应用下的所有授权（如封号/离职），并向所有已注册在线子站广播失效。
    pub async fn revoke_user_all(&self, mesh: &MeshClient, user_id: &str) -> Result<u64, IamError> {
        let removed = self.store.revoke_user_all(user_id).await?;
        let invalidation = IamInvalidation::for_user(user_id, "user_revoked");
        self.broadcast_invalidation(mesh, None, &invalidation).await;
        Ok(removed)
    }

    async fn broadcast_invalidation(
        &self,
        mesh: &MeshClient,
        target_app: Option<&str>,
        invalidation: &IamInvalidation,
    ) {
        let targets: Vec<String> = match target_app {
            Some(slug) if slug != WILDCARD_APP_SLUG => vec![slug.to_owned()],
            _ => match self.store.list_apps().await {
                Ok(apps) => apps
                    .into_iter()
                    .map(|app| app.app_slug)
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect(),
                Err(err) => {
                    tracing::warn!(
                        error = %err,
                        reason = %invalidation.reason,
                        "failed to list apps for mesh iam invalidation fanout"
                    );
                    return;
                }
            },
        };

        let futures = targets.into_iter().map(|target| {
            let mesh = mesh.clone();
            let invalidation = invalidation.clone();
            async move {
                match mesh
                    .peer(&target)
                    .broadcast_all(TOPIC_INVALIDATE, &invalidation)
                    .await
                {
                    Ok(report) if !report.is_all_delivered() => {
                        tracing::warn!(
                            target = %target,
                            delivered = report.delivered,
                            total = report.total,
                            reason = %invalidation.reason,
                            "mesh iam invalidation partially failed"
                        );
                    }
                    Ok(_) => {}
                    Err(MeshError::PeerOffline { .. } | MeshError::NotRegistered) => {
                        tracing::debug!(
                            target = %target,
                            reason = %invalidation.reason,
                            "skip mesh iam invalidation for offline peer"
                        );
                    }
                    Err(err) => {
                        tracing::warn!(
                            target = %target,
                            error = %err,
                            reason = %invalidation.reason,
                            "mesh iam invalidation broadcast failed"
                        );
                    }
                }
            }
        });
        futures_util::future::join_all(futures).await;
    }

    pub(crate) fn install_handlers(&self, handlers: &mut MeshHandlers) {
        let reg_store = Arc::clone(&self.store);
        handlers.insert_call(
            RPC_REGISTER_APP,
            move |_caller: MeshCaller, manifest: AppManifest| {
                let store = Arc::clone(&reg_store);
                async move {
                    let app_slug = manifest.app_slug.clone();
                    store.register_app(manifest).await.map_err(AppErr::from)?;
                    Ok(RegisterAppAck { app_slug })
                }
            },
        );

        let resolve_store = Arc::clone(&self.store);
        handlers.insert_call(
            RPC_RESOLVE_ACCESS,
            move |_caller: MeshCaller, req: ResolveAccessRequest| {
                let store = Arc::clone(&resolve_store);
                async move {
                    store
                        .resolve_access(&req.user_id, &req.tenant_id, &req.app_slug)
                        .await
                        .map_err(AppErr::from)
                }
            },
        );

        let list_store = Arc::clone(&self.store);
        handlers.insert_call(RPC_LIST_APPS, move |_caller: MeshCaller, _req: ()| {
            let store = Arc::clone(&list_store);
            async move { store.list_apps().await.map_err(AppErr::from) }
        });
    }
}
