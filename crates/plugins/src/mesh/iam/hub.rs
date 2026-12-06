use crate::mesh::client::MeshClient;
use crate::mesh::error::MeshError;
use crate::mesh::iam::error::IamError;
use crate::mesh::iam::store::{GrantFilter, GrantPage, IamStore, MemoryIamStore};
use crate::mesh::iam::types::{
    AppGrant, AppManifest, IamInvalidation, ResolvedAccess, WILDCARD_APP_SLUG,
};
use crate::mesh::iam::TOPIC_INVALIDATE;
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

    /// 本地注册或更新子应用清单与权限字典（权威全量写入，供后台运维编辑或总台直写）。
    pub async fn register_app_local(&self, manifest: AppManifest) -> Result<(), IamError> {
        self.store.register_app(manifest).await
    }

    /// 处理子站（Spoke）主动上报的清单：显式非空值优先，未声明的展示/层级元数据保留库中已有运维配置。
    pub async fn register_app_from_spoke(
        &self,
        mut manifest: AppManifest,
    ) -> Result<(), IamError> {
        if let Some(existing) = self
            .store
            .list_apps()
            .await?
            .into_iter()
            .find(|app| app.app_slug == manifest.app_slug)
        {
            manifest.description = manifest.description.or(existing.description);
            manifest.icon = manifest.icon.or(existing.icon);
            manifest.category = manifest.category.or(existing.category);
            manifest.parent = manifest.parent.or(existing.parent);
            if manifest.sort_order == 0 {
                manifest.sort_order = existing.sort_order;
            }
        }
        self.store.register_app(manifest).await
    }

    /// 查询所有已向总台注册的子应用清单（按 `app_slug` 排序）。
    pub async fn registered_apps(&self) -> Result<Vec<AppManifest>, IamError> {
        self.store.list_apps().await
    }

    /// 移除已下线的子应用清单。
    pub async fn remove_app(&self, app_slug: &str) -> Result<bool, IamError> {
        self.store.remove_app(app_slug).await
    }

    /// 按过滤条件分页查询全部授权记录。
    pub async fn list_grants(
        &self,
        filter: GrantFilter,
        offset: u64,
        limit: u64,
    ) -> Result<GrantPage, IamError> {
        self.store.list_grants(filter, offset, limit).await
    }

    /// 按主键读取单条授权记录。
    pub async fn get_grant(
        &self,
        user_id: &str,
        tenant_id: &str,
        app_slug: &str,
    ) -> Result<Option<AppGrant>, IamError> {
        self.store.get_grant(user_id, tenant_id, app_slug).await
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

    /// 写入或更新授权，并自动向全部已注册在线子站扇出 `iam.invalidate` 缓存失效通知（确保目标站权限与其他子站侧栏 `accessible_apps` 同步更新）。
    pub async fn grant(&self, mesh: &MeshClient, grant: AppGrant) -> Result<AppGrant, IamError> {
        let saved = self.store.upsert_grant(grant).await?;
        let invalidation = IamInvalidation::for_user_tenant(
            &saved.user_id,
            &saved.tenant_id,
            None,
            "grant_updated",
        );
        self.broadcast_invalidation(mesh, Some(&saved.app_slug), &invalidation)
            .await;
        Ok(saved)
    }

    /// 撤销单条应用授权，并自动向全部已注册在线子站扇出 `iam.invalidate` 缓存失效通知（确保目标站权限与其他子站侧栏 `accessible_apps` 同步更新）。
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
        let invalidation =
            IamInvalidation::for_user_tenant(user_id, tenant_id, None, "grant_revoked");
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

    /// 仅向全部已注册在线子站广播指定用户的缓存失效（不删除授权），供改密/重置 2FA 等场景使用；Mesh 未启用时安全 no-op。
    pub async fn broadcast_user_invalidation(
        &self,
        mesh: &MeshClient,
        user_id: &str,
        reason: &str,
    ) {
        let invalidation = IamInvalidation::for_user(user_id, reason);
        self.broadcast_invalidation(mesh, None, &invalidation).await;
    }

    /// 仅向全部已注册在线子站广播指定用户在某租户下的缓存失效（不删除授权），供改角色/移出租户等场景使用；Mesh 未启用时安全 no-op。
    pub async fn broadcast_user_tenant_invalidation(
        &self,
        mesh: &MeshClient,
        user_id: &str,
        tenant_id: &str,
        reason: &str,
    ) {
        let invalidation = IamInvalidation::for_user_tenant(user_id, tenant_id, None, reason);
        self.broadcast_invalidation(mesh, None, &invalidation).await;
    }

    /// 仅向全部已注册在线子站广播全量缓存失效（供修改应用分类/目录/排序等清单元数据后实时刷新全站切换器）。
    pub async fn broadcast_all_invalidation(&self, mesh: &MeshClient, reason: &str) {
        let invalidation = IamInvalidation::all(reason);
        self.broadcast_invalidation(mesh, None, &invalidation).await;
    }

    async fn broadcast_invalidation(
        &self,
        mesh: &MeshClient,
        extra_target_app: Option<&str>,
        invalidation: &IamInvalidation,
    ) {
        let mut target_set = match self.store.list_apps().await {
            Ok(apps) => apps
                .into_iter()
                .map(|app| app.app_slug)
                .collect::<BTreeSet<_>>(),
            Err(err) => {
                tracing::warn!(
                    error = %err,
                    reason = %invalidation.reason,
                    "failed to list apps for mesh iam invalidation fanout"
                );
                BTreeSet::new()
            }
        };
        if let Some(slug) = extra_target_app.filter(|slug| *slug != WILDCARD_APP_SLUG) {
            target_set.insert(slug.to_owned());
        }
        if target_set.is_empty() {
            return;
        }
        let targets: Vec<String> = target_set.into_iter().collect();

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
}
