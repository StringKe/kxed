use crate::mesh::client::MeshClient;
use crate::mesh::iam::error::IamError;
use crate::mesh::iam::store::{
    IamStore, MemoryIamStore, RoleFilter, RolePage, UserRoleFilter, UserRolePage,
};
use crate::mesh::iam::types::{
    AppManifest, IamInvalidation, IamRole, ResolvedAccess, DEFAULT_TENANT_ID,
};
use std::sync::Arc;

/// 跨应用统一身份与标准 RBAC 总台（Hub）运行时句柄。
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
    pub async fn register_app_from_spoke(&self, mut manifest: AppManifest) -> Result<(), IamError> {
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

    /// 查询所有已向总台注册的子应用清单（按 `sort_order, app_slug` 排序）。
    pub async fn registered_apps(&self) -> Result<Vec<AppManifest>, IamError> {
        self.store.list_apps().await
    }

    /// 移除已下线的子应用清单。
    pub async fn remove_app(&self, app_slug: &str) -> Result<bool, IamError> {
        self.store.remove_app(app_slug).await
    }

    /// 按主键读取单个角色。
    pub async fn get_role(&self, role_id: &str) -> Result<Option<IamRole>, IamError> {
        self.store.get_role(role_id).await
    }

    /// 按唯一 `slug` 读取单个角色。
    pub async fn get_role_by_slug(&self, slug: &str) -> Result<Option<IamRole>, IamError> {
        self.store.get_role_by_slug(slug).await
    }

    /// 按过滤条件分页查询角色。
    pub async fn list_roles(
        &self,
        filter: RoleFilter,
        offset: u64,
        limit: u64,
    ) -> Result<RolePage, IamError> {
        self.store.list_roles(filter, offset, limit).await
    }

    /// 创建或更新角色；传入 `Some(mesh)` 时自动计算受影响用户向在线子站扇出 `iam.invalidate` 驱逐缓存，`None` 仅落库不广播。
    pub async fn upsert_role(
        &self,
        mesh: Option<&MeshClient>,
        role: IamRole,
    ) -> Result<IamRole, IamError> {
        let saved = self.store.upsert_role(role).await?;
        if let Some(mesh) = mesh {
            let assignees = self.store.list_role_assignees(&saved.id).await?;
            self.invalidate_assignees(mesh, &assignees, "role_updated")
                .await;
        }
        Ok(saved)
    }

    /// 删除角色及其全部用户绑定；传入 `Some(mesh)` 时自动向在线子站扇出 `iam.invalidate` 驱逐受影响用户缓存，`None` 仅落库不广播。
    pub async fn delete_role(
        &self,
        mesh: Option<&MeshClient>,
        role_id: &str,
    ) -> Result<bool, IamError> {
        let deleted = self.store.delete_role(role_id).await?;
        if let Some(mesh) = mesh.filter(|_| deleted.existed || !deleted.affected_users.is_empty()) {
            self.invalidate_assignees(mesh, &deleted.affected_users, "role_deleted")
                .await;
        }
        Ok(deleted.existed)
    }

    /// 单组织默认入口：为主体绑定单个角色（默认 `"default"` 组织）；传入 `Some(mesh)` 时自动广播失效，`None` 仅落库。
    pub async fn assign_role(
        &self,
        mesh: Option<&MeshClient>,
        user_id: &str,
        role_id: &str,
    ) -> Result<bool, IamError> {
        self.assign_role_in_tenant(mesh, user_id, DEFAULT_TENANT_ID, role_id)
            .await
    }

    /// 为主体在指定租户下绑定单个角色；传入 `Some(mesh)` 时自动向在线子站广播失效，`None` 仅落库不广播。
    pub async fn assign_role_in_tenant(
        &self,
        mesh: Option<&MeshClient>,
        user_id: &str,
        tenant_id: &str,
        role_id: &str,
    ) -> Result<bool, IamError> {
        let added = self.store.assign_role(user_id, tenant_id, role_id).await?;
        self.maybe_broadcast_user_tenant(mesh, user_id, tenant_id, "user_role_assigned")
            .await;
        Ok(added)
    }

    /// 单组织默认入口：解除主体的单个角色绑定（默认 `"default"` 组织）。
    pub async fn unassign_role(
        &self,
        mesh: Option<&MeshClient>,
        user_id: &str,
        role_id: &str,
    ) -> Result<bool, IamError> {
        self.unassign_role_in_tenant(mesh, user_id, DEFAULT_TENANT_ID, role_id)
            .await
    }

    /// 解除主体在指定租户下的单个角色绑定；传入 `Some(mesh)` 时自动向在线子站广播失效，`None` 仅落库不广播。
    pub async fn unassign_role_in_tenant(
        &self,
        mesh: Option<&MeshClient>,
        user_id: &str,
        tenant_id: &str,
        role_id: &str,
    ) -> Result<bool, IamError> {
        let removed = self
            .store
            .unassign_role(user_id, tenant_id, role_id)
            .await?;
        self.maybe_broadcast_user_tenant(mesh, user_id, tenant_id, "user_role_unassigned")
            .await;
        Ok(removed)
    }

    /// 单组织默认入口：全量设置主体在默认组织（`"default"`）下的角色集合。
    pub async fn set_user_roles(
        &self,
        mesh: Option<&MeshClient>,
        user_id: &str,
        role_ids: &[String],
    ) -> Result<Vec<String>, IamError> {
        self.set_user_roles_in_tenant(mesh, user_id, DEFAULT_TENANT_ID, role_ids)
            .await
    }

    /// 全量设置主体在指定租户下的角色集合（空集合即清空全部角色）；传入 `Some(mesh)` 时自动向在线子站广播失效，`None` 仅落库不广播。
    pub async fn set_user_roles_in_tenant(
        &self,
        mesh: Option<&MeshClient>,
        user_id: &str,
        tenant_id: &str,
        role_ids: &[String],
    ) -> Result<Vec<String>, IamError> {
        let saved = self
            .store
            .set_user_roles(user_id, tenant_id, role_ids)
            .await?;
        self.maybe_broadcast_user_tenant(mesh, user_id, tenant_id, "user_roles_updated")
            .await;
        Ok(saved)
    }

    /// 单组织默认入口：查询主体在默认组织（`"default"`）下的全部角色实体。
    pub async fn list_user_roles(&self, user_id: &str) -> Result<Vec<IamRole>, IamError> {
        self.list_user_roles_in_tenant(user_id, DEFAULT_TENANT_ID)
            .await
    }

    /// 查询主体在某租户下的全部角色实体。
    pub async fn list_user_roles_in_tenant(
        &self,
        user_id: &str,
        tenant_id: &str,
    ) -> Result<Vec<IamRole>, IamError> {
        self.store.list_user_roles(user_id, tenant_id).await
    }

    /// 分页查询按 `(user_id, tenant_id)` 聚合的用户角色分配记录。
    pub async fn list_user_role_bindings(
        &self,
        filter: UserRoleFilter,
        offset: u64,
        limit: u64,
    ) -> Result<UserRolePage, IamError> {
        self.store
            .list_user_role_bindings(filter, offset, limit)
            .await
    }

    /// 单组织默认入口：在总台本地解析主体在默认组织（`"default"`）下对目标应用的最终权限。
    pub async fn resolve_local(
        &self,
        user_id: &str,
        app_slug: &str,
    ) -> Result<ResolvedAccess, IamError> {
        self.resolve_local_in_tenant(user_id, DEFAULT_TENANT_ID, app_slug)
            .await
    }

    /// 在总台本地解析主体在指定租户下对目标应用的最终权限、生效角色与可进入应用列表。
    pub async fn resolve_local_in_tenant(
        &self,
        user_id: &str,
        tenant_id: &str,
        app_slug: &str,
    ) -> Result<ResolvedAccess, IamError> {
        self.store
            .resolve_access(user_id, tenant_id, app_slug)
            .await
    }

    /// 撤销指定用户在全租户下的全部角色绑定（如封号/离职）；传入 `Some(mesh)` 时向所有已注册在线子站广播失效，`None` 仅落库不广播。
    pub async fn revoke_user_all(
        &self,
        mesh: Option<&MeshClient>,
        user_id: &str,
    ) -> Result<u64, IamError> {
        let removed = self.store.revoke_user_all(user_id).await?;
        if let Some(mesh) = mesh {
            let invalidation = IamInvalidation::for_user(user_id, "user_revoked");
            self.broadcast_invalidation(mesh, None, &invalidation).await;
        }
        Ok(removed)
    }

    /// 仅向全部已注册在线子站广播指定用户的缓存失效（不删除绑定），供改密/重置 2FA 等场景使用。
    pub async fn broadcast_user_invalidation(
        &self,
        mesh: &MeshClient,
        user_id: &str,
        reason: &str,
    ) {
        let invalidation = IamInvalidation::for_user(user_id, reason);
        self.broadcast_invalidation(mesh, None, &invalidation).await;
    }

    /// 仅向全部已注册在线子站广播指定用户在某租户下的缓存失效（不删除绑定）。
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

    /// 仅向全部已注册在线子站广播全量缓存失效（供修改应用分类/目录/排序后实时刷新全站切换器）。
    pub async fn broadcast_all_invalidation(&self, mesh: &MeshClient, reason: &str) {
        let invalidation = IamInvalidation::all(reason);
        self.broadcast_invalidation(mesh, None, &invalidation).await;
    }
}
