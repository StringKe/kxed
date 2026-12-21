//! 多租户存储扩展契约（`<p>_tenants` / `<p>_memberships` / `<p>_tenant_invitations`）。

use super::{PageResult, TenantSortBy};
use crate::identity::error::IdentityError;
use crate::identity::model::{
    MembershipRecord, TenantInvitationRecord, TenantRecord, TenantStatus,
};
use kxed_core::auth::BoxFuture;

/// 多租户存储异步契约（由 `MemoryIdentityStore` 与 `SqlIdentityStore` 共同实现）。
pub trait TenancyStore: Send + Sync + 'static {
    /// 创建租户（已存在返回 `Ok(false)`）。
    fn create_tenant<'a>(
        &'a self,
        tenant: TenantRecord,
    ) -> BoxFuture<'a, Result<bool, IdentityError>>;

    /// 查找租户（忽略已软删）。
    fn find_tenant<'a>(
        &'a self,
        tenant_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<TenantRecord>, IdentityError>>;

    /// 更新租户状态或名称（校验乐观锁）。
    fn update_tenant<'a>(
        &'a self,
        tenant: TenantRecord,
    ) -> BoxFuture<'a, Result<TenantRecord, IdentityError>>;

    /// 分页列出租户。
    fn list_tenants<'a>(
        &'a self,
        realm_id: Option<&'a str>,
        sort: TenantSortBy,
        offset: u64,
        limit: u64,
    ) -> BoxFuture<'a, Result<PageResult<TenantRecord>, IdentityError>>;

    /// 新增租户成员关系（新增返回 `Ok(true)`，已是活跃成员返回 `Ok(false)`）。
    fn add_membership<'a>(
        &'a self,
        membership: MembershipRecord,
    ) -> BoxFuture<'a, Result<bool, IdentityError>>;

    /// 更新成员角色或移出租户（移出时清空 `active_membership_key` 并写 `deleted_at`）。
    fn update_membership<'a>(
        &'a self,
        membership: MembershipRecord,
    ) -> BoxFuture<'a, Result<MembershipRecord, IdentityError>>;

    /// 查询用户在指定租户的活跃成员关系。
    fn find_active_membership<'a>(
        &'a self,
        tenant_id: &'a str,
        user_id: i64,
    ) -> BoxFuture<'a, Result<Option<MembershipRecord>, IdentityError>>;

    /// 列出用户所属的全部活跃租户成员关系。
    fn list_memberships_by_user(
        &self,
        user_id: i64,
    ) -> BoxFuture<'_, Result<Vec<MembershipRecord>, IdentityError>>;

    /// 分页列出某租户下的活跃成员。
    fn list_memberships_by_tenant<'a>(
        &'a self,
        tenant_id: &'a str,
        offset: u64,
        limit: u64,
    ) -> BoxFuture<'a, Result<PageResult<MembershipRecord>, IdentityError>>;

    /// 统计租户下拥有指定角色集合的活跃成员数（用于 `LastManager` 防锁死校验）。
    fn count_active_members_with_roles<'a>(
        &'a self,
        tenant_id: &'a str,
        roles: &'a [String],
    ) -> BoxFuture<'a, Result<u64, IdentityError>>;

    /// 写入租户一次性邀请记录。
    fn insert_tenant_invitation<'a>(
        &'a self,
        invitation: TenantInvitationRecord,
    ) -> BoxFuture<'a, Result<TenantInvitationRecord, IdentityError>>;

    /// 按邀请令牌哈希查找邀请。
    fn find_tenant_invitation_by_hash<'a>(
        &'a self,
        token_hash: &'a str,
    ) -> BoxFuture<'a, Result<Option<TenantInvitationRecord>, IdentityError>>;

    /// 更新租户邀请状态（接受/吊销/过期）。
    fn update_tenant_invitation<'a>(
        &'a self,
        invitation: TenantInvitationRecord,
    ) -> BoxFuture<'a, Result<TenantInvitationRecord, IdentityError>>;
}

/// 判断租户是否处于未软删且活跃的状态。
pub fn is_tenant_active(tenant: &TenantRecord) -> bool {
    tenant.deleted_at.is_none() && tenant.status == TenantStatus::Active
}
