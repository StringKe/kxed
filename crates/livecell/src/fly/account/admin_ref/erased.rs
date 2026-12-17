use crate::fly::account::{
    AccountAdmin, AccountError, AccountRecord, AccountTenant, MemberListSort, MemberRecord,
    NewAccount, TenantListSort, TotpRekey, UserListSort,
};
use crate::sdui::ComponentFuture;
use std::any::Any;

type AdminFuture<'a, T> = ComponentFuture<'a, Result<T, AccountError>>;

/// 返回 `impl Future` 的 trait 不能做成 trait object，宿主经这一层装箱持有管理面。
pub(super) trait ErasedAccountAdmin: Send + Sync {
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
    fn list_tenants<'a>(
        &'a self,
        after: Option<&'a str>,
        limit: u64,
    ) -> AdminFuture<'a, Vec<AccountTenant>>;
    fn list_tenants_sorted<'a>(
        &'a self,
        sort: TenantListSort,
        after: Option<&'a str>,
        limit: u64,
    ) -> AdminFuture<'a, Vec<AccountTenant>>;
    fn list_tenants_page(
        &self,
        sort: TenantListSort,
        offset: u64,
        limit: u64,
    ) -> AdminFuture<'_, (Vec<AccountTenant>, u64)>;
    fn list_users_page<'a>(
        &'a self,
        prefix: Option<&'a str>,
        sort: UserListSort,
        offset: u64,
        limit: u64,
    ) -> AdminFuture<'a, (Vec<AccountRecord>, u64)>;
    fn list_members_in_tenant_page<'a>(
        &'a self,
        tenant: &'a str,
        sort: MemberListSort,
        offset: u64,
        limit: u64,
    ) -> AdminFuture<'a, (Vec<MemberRecord>, u64)>;
    fn min_password_chars(&self) -> usize;
    fn create_user<'a>(&'a self, account: NewAccount<'a>) -> AdminFuture<'a, i64>;
    fn find_user_id<'a>(&'a self, username: &'a str) -> AdminFuture<'a, Option<i64>>;
    fn find_by_username<'a>(&'a self, username: &'a str) -> AdminFuture<'a, Option<AccountRecord>>;
    fn find_by_id(&self, user: i64) -> AdminFuture<'_, Option<AccountRecord>>;
    fn find_security_stamp(&self, user: i64) -> AdminFuture<'_, Option<String>>;
    fn list_users(&self, after: Option<i64>, limit: u64) -> AdminFuture<'_, Vec<AccountRecord>>;
    fn list_users_sorted<'a>(
        &'a self,
        sort: UserListSort,
        after: Option<&'a str>,
        limit: u64,
    ) -> AdminFuture<'a, Vec<AccountRecord>>;
    fn list_users_by_prefix<'a>(
        &'a self,
        prefix: &'a str,
        after: Option<&'a str>,
        limit: u64,
    ) -> AdminFuture<'a, Vec<AccountRecord>>;
    fn list_users_by_prefix_sorted<'a>(
        &'a self,
        prefix: &'a str,
        sort: UserListSort,
        after: Option<&'a str>,
        limit: u64,
    ) -> AdminFuture<'a, Vec<AccountRecord>>;
    fn list_members<'a>(
        &'a self,
        tenant: &'a str,
        after: Option<i64>,
        limit: u64,
    ) -> AdminFuture<'a, Vec<MemberRecord>>;
    fn list_members_sorted<'a>(
        &'a self,
        tenant: &'a str,
        sort: MemberListSort,
        after: Option<&'a str>,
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
    ) -> AdminFuture<'a, ()>;
    fn remove_member<'a>(&'a self, user: i64, tenant: &'a str) -> AdminFuture<'a, ()>;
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

    fn list_tenants<'a>(
        &'a self,
        after: Option<&'a str>,
        limit: u64,
    ) -> AdminFuture<'a, Vec<AccountTenant>> {
        Box::pin(AccountAdmin::list_tenants(self, after, limit))
    }

    fn list_tenants_sorted<'a>(
        &'a self,
        sort: TenantListSort,
        after: Option<&'a str>,
        limit: u64,
    ) -> AdminFuture<'a, Vec<AccountTenant>> {
        Box::pin(AccountAdmin::list_tenants_sorted(self, sort, after, limit))
    }

    fn list_tenants_page(
        &self,
        sort: TenantListSort,
        offset: u64,
        limit: u64,
    ) -> AdminFuture<'_, (Vec<AccountTenant>, u64)> {
        Box::pin(AccountAdmin::list_tenants_page(self, sort, offset, limit))
    }

    fn list_users_page<'a>(
        &'a self,
        prefix: Option<&'a str>,
        sort: UserListSort,
        offset: u64,
        limit: u64,
    ) -> AdminFuture<'a, (Vec<AccountRecord>, u64)> {
        Box::pin(AccountAdmin::list_users_page(
            self, prefix, sort, offset, limit,
        ))
    }

    fn list_members_in_tenant_page<'a>(
        &'a self,
        tenant: &'a str,
        sort: MemberListSort,
        offset: u64,
        limit: u64,
    ) -> AdminFuture<'a, (Vec<MemberRecord>, u64)> {
        Box::pin(AccountAdmin::list_members_in_tenant_page(
            self, tenant, sort, offset, limit,
        ))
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

    fn find_security_stamp(&self, user: i64) -> AdminFuture<'_, Option<String>> {
        Box::pin(AccountAdmin::find_security_stamp(self, user))
    }

    fn list_users(&self, after: Option<i64>, limit: u64) -> AdminFuture<'_, Vec<AccountRecord>> {
        Box::pin(AccountAdmin::list_users(self, after, limit))
    }

    fn list_users_sorted<'a>(
        &'a self,
        sort: UserListSort,
        after: Option<&'a str>,
        limit: u64,
    ) -> AdminFuture<'a, Vec<AccountRecord>> {
        Box::pin(AccountAdmin::list_users_sorted(self, sort, after, limit))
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

    fn list_users_by_prefix_sorted<'a>(
        &'a self,
        prefix: &'a str,
        sort: UserListSort,
        after: Option<&'a str>,
        limit: u64,
    ) -> AdminFuture<'a, Vec<AccountRecord>> {
        Box::pin(AccountAdmin::list_users_by_prefix_sorted(
            self, prefix, sort, after, limit,
        ))
    }

    fn list_members<'a>(
        &'a self,
        tenant: &'a str,
        after: Option<i64>,
        limit: u64,
    ) -> AdminFuture<'a, Vec<MemberRecord>> {
        Box::pin(AccountAdmin::list_members_in_tenant(
            self, tenant, after, limit,
        ))
    }

    fn list_members_sorted<'a>(
        &'a self,
        tenant: &'a str,
        sort: MemberListSort,
        after: Option<&'a str>,
        limit: u64,
    ) -> AdminFuture<'a, Vec<MemberRecord>> {
        Box::pin(AccountAdmin::list_members_in_tenant_sorted(
            self, tenant, sort, after, limit,
        ))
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
        Box::pin(AccountAdmin::add_member_in_tenant(self, user, tenant, role))
    }

    fn update_member<'a>(
        &'a self,
        user: i64,
        tenant: &'a str,
        role: &'a str,
    ) -> AdminFuture<'a, ()> {
        Box::pin(AccountAdmin::update_member_in_tenant(
            self, user, tenant, role,
        ))
    }

    fn remove_member<'a>(&'a self, user: i64, tenant: &'a str) -> AdminFuture<'a, ()> {
        Box::pin(AccountAdmin::remove_member_in_tenant(self, user, tenant))
    }

    fn find_role<'a>(&'a self, user: i64, tenant: &'a str) -> AdminFuture<'a, Option<String>> {
        Box::pin(AccountAdmin::find_role_in_tenant(self, user, tenant))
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
