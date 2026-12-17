mod erased;

use super::{
    AccountAdmin, AccountError, AccountRecord, AccountTenant, MemberListSort, MemberRecord,
    NewAccount, TenantListSort, TotpRekey, UserListSort, DEFAULT_TENANT, DEFAULT_TENANT_NAME,
};
use erased::ErasedAccountAdmin;

/// 装箱后的管理面，[`super::AccountService::admin_ref`] 返回它；方法与 [`AccountAdmin`] 一一对应。
#[derive(Clone, Copy)]
pub struct AccountAdminRef<'a>(&'a dyn ErasedAccountAdmin);

impl<'a> AccountAdminRef<'a> {
    pub fn new(admin: &'a impl AccountAdmin) -> Self {
        Self(admin)
    }

    /// 取回具体的 service，宿主据此调用只有它才有的方法，如 `SeaOrmAccountService::delete_user_within`；类型不符时为 `None`。
    pub fn downcast_ref<T: AccountAdmin>(&self) -> Option<&'a T> {
        let admin: &'a dyn ErasedAccountAdmin = self.0;
        admin.as_any().downcast_ref()
    }

    /// 返回是否新建，租户已存在时为 `false`，见 [`AccountAdmin::create_tenant`]。
    pub async fn create_tenant(&self, id: &str, name: &str) -> Result<bool, AccountError> {
        self.0.create_tenant(id, name).await
    }

    /// 返回是否建成，租户已存在时为 `false`，见 [`AccountAdmin::provision_tenant`]。
    pub async fn provision_tenant(
        &self,
        id: &str,
        name: &str,
        user: i64,
        role: &str,
    ) -> Result<bool, AccountError> {
        self.0.provision_tenant(id, name, user, role).await
    }

    pub async fn find_tenant(&self, id: &str) -> Result<Option<AccountTenant>, AccountError> {
        self.0.find_tenant(id).await
    }

    pub async fn list_tenants(
        &self,
        after: Option<&str>,
        limit: u64,
    ) -> Result<Vec<AccountTenant>, AccountError> {
        self.0.list_tenants(after, limit).await
    }

    pub async fn list_tenants_sorted(
        &self,
        sort: TenantListSort,
        after: Option<&str>,
        limit: u64,
    ) -> Result<Vec<AccountTenant>, AccountError> {
        self.0.list_tenants_sorted(sort, after, limit).await
    }

    pub async fn list_tenants_page(
        &self,
        sort: TenantListSort,
        offset: u64,
        limit: u64,
    ) -> Result<(Vec<AccountTenant>, u64), AccountError> {
        self.0.list_tenants_page(sort, offset, limit).await
    }

    pub async fn list_users_page(
        &self,
        prefix: Option<&str>,
        sort: UserListSort,
        offset: u64,
        limit: u64,
    ) -> Result<(Vec<AccountRecord>, u64), AccountError> {
        self.0.list_users_page(prefix, sort, offset, limit).await
    }

    pub async fn list_members_in_tenant_page(
        &self,
        tenant: &str,
        sort: MemberListSort,
        offset: u64,
        limit: u64,
    ) -> Result<(Vec<MemberRecord>, u64), AccountError> {
        self.0
            .list_members_in_tenant_page(tenant, sort, offset, limit)
            .await
    }

    pub async fn ensure_default_tenant(&self) -> Result<bool, AccountError> {
        self.0
            .create_tenant(DEFAULT_TENANT, DEFAULT_TENANT_NAME)
            .await
    }

    pub fn min_password_chars(&self) -> usize {
        self.0.min_password_chars()
    }

    pub async fn create_user(&self, account: NewAccount<'_>) -> Result<i64, AccountError> {
        self.0.create_user(account).await
    }

    pub async fn find_user_id(&self, username: &str) -> Result<Option<i64>, AccountError> {
        self.0.find_user_id(username).await
    }

    pub async fn find_by_username(
        &self,
        username: &str,
    ) -> Result<Option<AccountRecord>, AccountError> {
        self.0.find_by_username(username).await
    }

    pub async fn find_by_id(&self, user: i64) -> Result<Option<AccountRecord>, AccountError> {
        self.0.find_by_id(user).await
    }

    /// 停用或不存在的账户为 `None`，见 [`AccountAdmin::find_security_stamp`]。
    pub async fn find_security_stamp(&self, user: i64) -> Result<Option<String>, AccountError> {
        self.0.find_security_stamp(user).await
    }

    pub async fn list_users(
        &self,
        after: Option<i64>,
        limit: u64,
    ) -> Result<Vec<AccountRecord>, AccountError> {
        self.0.list_users(after, limit).await
    }

    pub async fn list_users_sorted(
        &self,
        sort: UserListSort,
        after: Option<&str>,
        limit: u64,
    ) -> Result<Vec<AccountRecord>, AccountError> {
        self.0.list_users_sorted(sort, after, limit).await
    }

    pub async fn list_users_by_prefix(
        &self,
        prefix: &str,
        after: Option<&str>,
        limit: u64,
    ) -> Result<Vec<AccountRecord>, AccountError> {
        self.0.list_users_by_prefix(prefix, after, limit).await
    }

    pub async fn list_users_by_prefix_sorted(
        &self,
        prefix: &str,
        sort: UserListSort,
        after: Option<&str>,
        limit: u64,
    ) -> Result<Vec<AccountRecord>, AccountError> {
        self.0
            .list_users_by_prefix_sorted(prefix, sort, after, limit)
            .await
    }

    pub async fn list_members(
        &self,
        after: Option<i64>,
        limit: u64,
    ) -> Result<Vec<MemberRecord>, AccountError> {
        self.list_members_in_tenant(DEFAULT_TENANT, after, limit)
            .await
    }

    pub async fn list_members_sorted(
        &self,
        sort: MemberListSort,
        after: Option<&str>,
        limit: u64,
    ) -> Result<Vec<MemberRecord>, AccountError> {
        self.list_members_in_tenant_sorted(DEFAULT_TENANT, sort, after, limit)
            .await
    }

    pub async fn list_members_in_tenant(
        &self,
        tenant: &str,
        after: Option<i64>,
        limit: u64,
    ) -> Result<Vec<MemberRecord>, AccountError> {
        self.0.list_members(tenant, after, limit).await
    }

    pub async fn list_members_in_tenant_sorted(
        &self,
        tenant: &str,
        sort: MemberListSort,
        after: Option<&str>,
        limit: u64,
    ) -> Result<Vec<MemberRecord>, AccountError> {
        self.0.list_members_sorted(tenant, sort, after, limit).await
    }

    pub async fn set_disabled(&self, user: i64, disabled: bool) -> Result<(), AccountError> {
        self.0.set_disabled(user, disabled).await
    }

    pub async fn set_password(&self, user: i64, password: &str) -> Result<(), AccountError> {
        self.0.set_password(user, password).await
    }

    pub async fn delete_user(&self, user: i64) -> Result<(), AccountError> {
        self.0.delete_user(user).await
    }

    /// 返回是否新加了成员关系（单组织默认 `"default"`），见 [`AccountAdmin::add_member`]。
    pub async fn add_member(&self, user: i64, role: &str) -> Result<bool, AccountError> {
        self.add_member_in_tenant(user, DEFAULT_TENANT, role).await
    }

    /// 返回是否新加了成员关系，见 [`AccountAdmin::add_member_in_tenant`]。
    pub async fn add_member_in_tenant(
        &self,
        user: i64,
        tenant: &str,
        role: &str,
    ) -> Result<bool, AccountError> {
        self.0.add_member(user, tenant, role).await
    }

    /// 修改默认组织中成员角色，见 [`AccountAdmin::update_member`]。
    pub async fn update_member(&self, user: i64, role: &str) -> Result<(), AccountError> {
        self.update_member_in_tenant(user, DEFAULT_TENANT, role)
            .await
    }

    /// 修改租户中成员角色，见 [`AccountAdmin::update_member_in_tenant`]。
    pub async fn update_member_in_tenant(
        &self,
        user: i64,
        tenant: &str,
        role: &str,
    ) -> Result<(), AccountError> {
        self.0.update_member(user, tenant, role).await
    }

    /// 从默认组织移出成员，见 [`AccountAdmin::remove_member`]。
    pub async fn remove_member(&self, user: i64) -> Result<(), AccountError> {
        self.remove_member_in_tenant(user, DEFAULT_TENANT).await
    }

    /// 从租户移出成员，见 [`AccountAdmin::remove_member_in_tenant`]。
    pub async fn remove_member_in_tenant(
        &self,
        user: i64,
        tenant: &str,
    ) -> Result<(), AccountError> {
        self.0.remove_member(user, tenant).await
    }

    pub async fn find_role(&self, user: i64) -> Result<Option<String>, AccountError> {
        self.find_role_in_tenant(user, DEFAULT_TENANT).await
    }

    pub async fn find_role_in_tenant(
        &self,
        user: i64,
        tenant: &str,
    ) -> Result<Option<String>, AccountError> {
        self.0.find_role(user, tenant).await
    }

    pub async fn import_totp(&self, user: i64, secret: &[u8]) -> Result<(), AccountError> {
        self.0.import_totp(user, secret).await
    }

    pub async fn reset_totp(&self, user: i64) -> Result<(), AccountError> {
        self.0.reset_totp(user).await
    }

    pub async fn rekey_totp(&self) -> Result<TotpRekey, AccountError> {
        self.0.rekey_totp().await
    }
}
