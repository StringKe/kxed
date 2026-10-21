use super::{
    AccountAdmin, AccountError, AccountRecord, AccountTenant, ManagerGuard, MemberRecord,
    NewAccount, TotpRekey,
};
use kxed_livecell_sdui::ComponentFuture;
use std::any::Any;

type AdminFuture<'a, T> = ComponentFuture<'a, Result<T, AccountError>>;

/// 返回 `impl Future` 的 trait 不能做成 trait object，宿主经这一层装箱持有管理面。
trait ErasedAccountAdmin: Send + Sync {
    fn as_any(&self) -> &dyn Any;
    fn create_tenant<'a>(&'a self, id: &'a str, name: &'a str) -> AdminFuture<'a, bool>;
    fn provision_tenant<'a>(
        &'a self,
        id: &'a str,
        name: &'a str,
        user: i64,
        role: &'a str,
    ) -> AdminFuture<'a, bool>;
    fn find_tenant<'a>(&'a self, id: &'a str) -> AdminFuture<'a, Option<AccountTenant>>;
    fn min_password_chars(&self) -> usize;
    fn create_user<'a>(&'a self, account: NewAccount<'a>) -> AdminFuture<'a, i64>;
    fn find_user_id<'a>(&'a self, username: &'a str) -> AdminFuture<'a, Option<i64>>;
    fn find_by_username<'a>(&'a self, username: &'a str) -> AdminFuture<'a, Option<AccountRecord>>;
    fn find_by_id(&self, user: i64) -> AdminFuture<'_, Option<AccountRecord>>;
    fn list_users(&self, after: Option<i64>, limit: u64) -> AdminFuture<'_, Vec<AccountRecord>>;
    fn list_users_by_prefix<'a>(
        &'a self,
        prefix: &'a str,
        after: Option<&'a str>,
        limit: u64,
    ) -> AdminFuture<'a, Vec<AccountRecord>>;
    fn list_members<'a>(
        &'a self,
        tenant: &'a str,
        after: Option<i64>,
        limit: u64,
    ) -> AdminFuture<'a, Vec<MemberRecord>>;
    fn set_disabled(&self, user: i64, disabled: bool) -> AdminFuture<'_, ()>;
    fn set_password<'a>(&'a self, user: i64, password: &'a str) -> AdminFuture<'a, ()>;
    fn delete_user(&self, user: i64) -> AdminFuture<'_, ()>;
    fn add_member<'a>(&'a self, user: i64, tenant: &'a str, role: &'a str)
        -> AdminFuture<'a, bool>;
    fn update_member<'a>(
        &'a self,
        user: i64,
        tenant: &'a str,
        role: &'a str,
        manager_guard: ManagerGuard<'a>,
    ) -> AdminFuture<'a, ()>;
    fn remove_member<'a>(
        &'a self,
        user: i64,
        tenant: &'a str,
        manager_guard: ManagerGuard<'a>,
    ) -> AdminFuture<'a, ()>;
    fn find_role<'a>(&'a self, user: i64, tenant: &'a str) -> AdminFuture<'a, Option<String>>;
    fn import_totp<'a>(&'a self, user: i64, secret: &'a [u8]) -> AdminFuture<'a, ()>;
    fn reset_totp(&self, user: i64) -> AdminFuture<'_, ()>;
    fn rekey_totp(&self) -> AdminFuture<'_, TotpRekey>;
}

impl<A: AccountAdmin> ErasedAccountAdmin for A {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn create_tenant<'a>(&'a self, id: &'a str, name: &'a str) -> AdminFuture<'a, bool> {
        Box::pin(AccountAdmin::create_tenant(self, id, name))
    }

    fn provision_tenant<'a>(
        &'a self,
        id: &'a str,
        name: &'a str,
        user: i64,
        role: &'a str,
    ) -> AdminFuture<'a, bool> {
        Box::pin(AccountAdmin::provision_tenant(self, id, name, user, role))
    }

    fn find_tenant<'a>(&'a self, id: &'a str) -> AdminFuture<'a, Option<AccountTenant>> {
        Box::pin(AccountAdmin::find_tenant(self, id))
    }

    fn min_password_chars(&self) -> usize {
        AccountAdmin::min_password_chars(self)
    }

    fn create_user<'a>(&'a self, account: NewAccount<'a>) -> AdminFuture<'a, i64> {
        Box::pin(AccountAdmin::create_user(self, account))
    }

    fn find_user_id<'a>(&'a self, username: &'a str) -> AdminFuture<'a, Option<i64>> {
        Box::pin(AccountAdmin::find_user_id(self, username))
    }

    fn find_by_username<'a>(&'a self, username: &'a str) -> AdminFuture<'a, Option<AccountRecord>> {
        Box::pin(AccountAdmin::find_by_username(self, username))
    }

    fn find_by_id(&self, user: i64) -> AdminFuture<'_, Option<AccountRecord>> {
        Box::pin(AccountAdmin::find_by_id(self, user))
    }

    fn list_users(&self, after: Option<i64>, limit: u64) -> AdminFuture<'_, Vec<AccountRecord>> {
        Box::pin(AccountAdmin::list_users(self, after, limit))
    }

    fn list_users_by_prefix<'a>(
        &'a self,
        prefix: &'a str,
        after: Option<&'a str>,
        limit: u64,
    ) -> AdminFuture<'a, Vec<AccountRecord>> {
        Box::pin(AccountAdmin::list_users_by_prefix(
            self, prefix, after, limit,
        ))
    }

    fn list_members<'a>(
        &'a self,
        tenant: &'a str,
        after: Option<i64>,
        limit: u64,
    ) -> AdminFuture<'a, Vec<MemberRecord>> {
        Box::pin(AccountAdmin::list_members(self, tenant, after, limit))
    }

    fn set_disabled(&self, user: i64, disabled: bool) -> AdminFuture<'_, ()> {
        Box::pin(AccountAdmin::set_disabled(self, user, disabled))
    }

    fn set_password<'a>(&'a self, user: i64, password: &'a str) -> AdminFuture<'a, ()> {
        Box::pin(AccountAdmin::set_password(self, user, password))
    }

    fn delete_user(&self, user: i64) -> AdminFuture<'_, ()> {
        Box::pin(AccountAdmin::delete_user(self, user))
    }

    fn add_member<'a>(
        &'a self,
        user: i64,
        tenant: &'a str,
        role: &'a str,
    ) -> AdminFuture<'a, bool> {
        Box::pin(AccountAdmin::add_member(self, user, tenant, role))
    }

    fn update_member<'a>(
        &'a self,
        user: i64,
        tenant: &'a str,
        role: &'a str,
        manager_guard: ManagerGuard<'a>,
    ) -> AdminFuture<'a, ()> {
        Box::pin(AccountAdmin::update_member(
            self,
            user,
            tenant,
            role,
            manager_guard,
        ))
    }

    fn remove_member<'a>(
        &'a self,
        user: i64,
        tenant: &'a str,
        manager_guard: ManagerGuard<'a>,
    ) -> AdminFuture<'a, ()> {
        Box::pin(AccountAdmin::remove_member(
            self,
            user,
            tenant,
            manager_guard,
        ))
    }

    fn find_role<'a>(&'a self, user: i64, tenant: &'a str) -> AdminFuture<'a, Option<String>> {
        Box::pin(AccountAdmin::find_role(self, user, tenant))
    }

    fn import_totp<'a>(&'a self, user: i64, secret: &'a [u8]) -> AdminFuture<'a, ()> {
        Box::pin(AccountAdmin::import_totp(self, user, secret))
    }

    fn reset_totp(&self, user: i64) -> AdminFuture<'_, ()> {
        Box::pin(AccountAdmin::reset_totp(self, user))
    }

    fn rekey_totp(&self) -> AdminFuture<'_, TotpRekey> {
        Box::pin(AccountAdmin::rekey_totp(self))
    }
}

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

    pub async fn list_users(
        &self,
        after: Option<i64>,
        limit: u64,
    ) -> Result<Vec<AccountRecord>, AccountError> {
        self.0.list_users(after, limit).await
    }

    pub async fn list_users_by_prefix(
        &self,
        prefix: &str,
        after: Option<&str>,
        limit: u64,
    ) -> Result<Vec<AccountRecord>, AccountError> {
        self.0.list_users_by_prefix(prefix, after, limit).await
    }

    pub async fn list_members(
        &self,
        tenant: &str,
        after: Option<i64>,
        limit: u64,
    ) -> Result<Vec<MemberRecord>, AccountError> {
        self.0.list_members(tenant, after, limit).await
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

    /// 返回是否新加了成员关系，见 [`AccountAdmin::add_member`]。
    pub async fn add_member(
        &self,
        user: i64,
        tenant: &str,
        role: &str,
    ) -> Result<bool, AccountError> {
        self.0.add_member(user, tenant, role).await
    }

    /// 会让租户里不再有管理员时返回 `LastManager`，见 [`AccountAdmin::update_member`]。
    pub async fn update_member(
        &self,
        user: i64,
        tenant: &str,
        role: &str,
        manager_guard: ManagerGuard<'_>,
    ) -> Result<(), AccountError> {
        self.0
            .update_member(user, tenant, role, manager_guard)
            .await
    }

    /// 会让租户里不再有管理员时返回 `LastManager`，见 [`AccountAdmin::remove_member`]。
    pub async fn remove_member(
        &self,
        user: i64,
        tenant: &str,
        manager_guard: ManagerGuard<'_>,
    ) -> Result<(), AccountError> {
        self.0.remove_member(user, tenant, manager_guard).await
    }

    pub async fn find_role(&self, user: i64, tenant: &str) -> Result<Option<String>, AccountError> {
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
