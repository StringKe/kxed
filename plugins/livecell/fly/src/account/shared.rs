use super::service::AccountService;
use super::{
    AccountAdminRef, AccountError, AccountLogin, AccountPrincipal, AccountProfile, AccountTenant,
    NewAccount, PendingTotp,
};
use kxed_livecell_sdui::{ComponentFuture, Viewer};
use std::net::IpAddr;
use std::sync::Arc;

type AccountFuture<'a, T> = ComponentFuture<'a, Result<T, AccountError>>;

/// 返回 `impl Future` 的 trait 不能做成 trait object，宿主 adapter 经这一层装箱持有账户 service。
trait ErasedAccountService: Send + Sync + 'static {
    fn login<'a>(
        &'a self,
        username: &'a str,
        password: &'a str,
        source: Option<IpAddr>,
    ) -> AccountFuture<'a, AccountLogin>;
    fn challenge<'a>(
        &'a self,
        principal: &'a AccountPrincipal,
        code: &'a str,
    ) -> AccountFuture<'a, AccountPrincipal>;
    fn is_session_valid<'a>(
        &'a self,
        viewer: &'a Viewer,
        stamp: &'a str,
    ) -> AccountFuture<'a, bool>;
    fn allows<'a>(
        &'a self,
        panel: &'a str,
        viewer: &'a Viewer,
        path: &'a str,
    ) -> AccountFuture<'a, bool>;
    fn profile<'a>(&'a self, viewer: &'a Viewer) -> AccountFuture<'a, AccountProfile>;
    fn update_profile<'a>(&'a self, viewer: &'a Viewer, name: &'a str) -> AccountFuture<'a, ()>;
    fn change_password<'a>(
        &'a self,
        viewer: &'a Viewer,
        current: &'a str,
        password: &'a str,
    ) -> AccountFuture<'a, ()>;
    fn tenants<'a>(&'a self, viewer: &'a Viewer) -> AccountFuture<'a, Vec<AccountTenant>>;
    fn tenants_capped<'a>(
        &'a self,
        viewer: &'a Viewer,
        search: Option<&'a str>,
        limit: usize,
    ) -> AccountFuture<'a, Vec<AccountTenant>>;
    fn find_member_tenant<'a>(
        &'a self,
        viewer: &'a Viewer,
        tenant: &'a str,
    ) -> AccountFuture<'a, Option<AccountTenant>>;
    fn select_tenant<'a>(&'a self, viewer: &'a Viewer, tenant: &'a str) -> AccountFuture<'a, ()>;
    fn begin_totp<'a>(
        &'a self,
        viewer: &'a Viewer,
        password: &'a str,
    ) -> AccountFuture<'a, PendingTotp>;
    fn confirm_totp<'a>(&'a self, viewer: &'a Viewer, code: &'a str) -> AccountFuture<'a, ()>;
    fn disable_totp<'a>(
        &'a self,
        viewer: &'a Viewer,
        password: &'a str,
        code: &'a str,
    ) -> AccountFuture<'a, ()>;
    fn confirm_password<'a>(
        &'a self,
        viewer: &'a Viewer,
        password: &'a str,
    ) -> AccountFuture<'a, ()>;
    fn register<'a>(
        &'a self,
        account: NewAccount<'a>,
        source: Option<IpAddr>,
    ) -> AccountFuture<'a, AccountPrincipal>;
    fn admin_ref(&self) -> Option<AccountAdminRef<'_>>;
    fn set_guard(&self, guard: &str) -> bool;
    fn clear_guard(&self, guard: &str);
}

impl<S: AccountService> ErasedAccountService for S {
    fn login<'a>(
        &'a self,
        username: &'a str,
        password: &'a str,
        source: Option<IpAddr>,
    ) -> AccountFuture<'a, AccountLogin> {
        Box::pin(AccountService::login(self, username, password, source))
    }

    fn challenge<'a>(
        &'a self,
        principal: &'a AccountPrincipal,
        code: &'a str,
    ) -> AccountFuture<'a, AccountPrincipal> {
        Box::pin(AccountService::challenge(self, principal, code))
    }

    fn is_session_valid<'a>(
        &'a self,
        viewer: &'a Viewer,
        stamp: &'a str,
    ) -> AccountFuture<'a, bool> {
        Box::pin(AccountService::is_session_valid(self, viewer, stamp))
    }

    fn allows<'a>(
        &'a self,
        panel: &'a str,
        viewer: &'a Viewer,
        path: &'a str,
    ) -> AccountFuture<'a, bool> {
        Box::pin(AccountService::allows(self, panel, viewer, path))
    }

    fn profile<'a>(&'a self, viewer: &'a Viewer) -> AccountFuture<'a, AccountProfile> {
        Box::pin(AccountService::profile(self, viewer))
    }

    fn update_profile<'a>(&'a self, viewer: &'a Viewer, name: &'a str) -> AccountFuture<'a, ()> {
        Box::pin(AccountService::update_profile(self, viewer, name))
    }

    fn change_password<'a>(
        &'a self,
        viewer: &'a Viewer,
        current: &'a str,
        password: &'a str,
    ) -> AccountFuture<'a, ()> {
        Box::pin(AccountService::change_password(
            self, viewer, current, password,
        ))
    }

    fn tenants<'a>(&'a self, viewer: &'a Viewer) -> AccountFuture<'a, Vec<AccountTenant>> {
        Box::pin(AccountService::tenants(self, viewer))
    }

    fn tenants_capped<'a>(
        &'a self,
        viewer: &'a Viewer,
        search: Option<&'a str>,
        limit: usize,
    ) -> AccountFuture<'a, Vec<AccountTenant>> {
        Box::pin(AccountService::tenants_capped(self, viewer, search, limit))
    }

    fn find_member_tenant<'a>(
        &'a self,
        viewer: &'a Viewer,
        tenant: &'a str,
    ) -> AccountFuture<'a, Option<AccountTenant>> {
        Box::pin(AccountService::find_member_tenant(self, viewer, tenant))
    }

    fn select_tenant<'a>(&'a self, viewer: &'a Viewer, tenant: &'a str) -> AccountFuture<'a, ()> {
        Box::pin(AccountService::select_tenant(self, viewer, tenant))
    }

    fn begin_totp<'a>(
        &'a self,
        viewer: &'a Viewer,
        password: &'a str,
    ) -> AccountFuture<'a, PendingTotp> {
        Box::pin(AccountService::begin_totp(self, viewer, password))
    }

    fn confirm_totp<'a>(&'a self, viewer: &'a Viewer, code: &'a str) -> AccountFuture<'a, ()> {
        Box::pin(AccountService::confirm_totp(self, viewer, code))
    }

    fn disable_totp<'a>(
        &'a self,
        viewer: &'a Viewer,
        password: &'a str,
        code: &'a str,
    ) -> AccountFuture<'a, ()> {
        Box::pin(AccountService::disable_totp(self, viewer, password, code))
    }

    fn confirm_password<'a>(
        &'a self,
        viewer: &'a Viewer,
        password: &'a str,
    ) -> AccountFuture<'a, ()> {
        Box::pin(AccountService::confirm_password(self, viewer, password))
    }

    fn register<'a>(
        &'a self,
        account: NewAccount<'a>,
        source: Option<IpAddr>,
    ) -> AccountFuture<'a, AccountPrincipal> {
        Box::pin(AccountService::register(self, account, source))
    }

    fn admin_ref(&self) -> Option<AccountAdminRef<'_>> {
        AccountService::admin_ref(self)
    }

    fn set_guard(&self, guard: &str) -> bool {
        AccountService::set_guard(self, guard)
    }

    fn clear_guard(&self, guard: &str) {
        AccountService::clear_guard(self, guard)
    }
}

/// 装箱后的账户 service，`FlyAccounts` 持有它；方法与 [`AccountService`] 一一对应。
#[derive(Clone)]
pub struct SharedAccountService(Arc<dyn ErasedAccountService>);

impl SharedAccountService {
    pub fn new(service: impl AccountService) -> Self {
        Self(Arc::new(service))
    }

    pub async fn login(
        &self,
        username: &str,
        password: &str,
        source: Option<IpAddr>,
    ) -> Result<AccountLogin, AccountError> {
        ErasedAccountService::login(&*self.0, username, password, source).await
    }

    pub async fn challenge(
        &self,
        principal: &AccountPrincipal,
        code: &str,
    ) -> Result<AccountPrincipal, AccountError> {
        ErasedAccountService::challenge(&*self.0, principal, code).await
    }

    pub async fn is_session_valid(
        &self,
        viewer: &Viewer,
        stamp: &str,
    ) -> Result<bool, AccountError> {
        ErasedAccountService::is_session_valid(&*self.0, viewer, stamp).await
    }

    pub async fn allows(
        &self,
        panel: &str,
        viewer: &Viewer,
        path: &str,
    ) -> Result<bool, AccountError> {
        ErasedAccountService::allows(&*self.0, panel, viewer, path).await
    }

    pub async fn profile(&self, viewer: &Viewer) -> Result<AccountProfile, AccountError> {
        ErasedAccountService::profile(&*self.0, viewer).await
    }

    pub async fn update_profile(&self, viewer: &Viewer, name: &str) -> Result<(), AccountError> {
        ErasedAccountService::update_profile(&*self.0, viewer, name).await
    }

    pub async fn change_password(
        &self,
        viewer: &Viewer,
        current: &str,
        password: &str,
    ) -> Result<(), AccountError> {
        ErasedAccountService::change_password(&*self.0, viewer, current, password).await
    }

    pub async fn tenants(&self, viewer: &Viewer) -> Result<Vec<AccountTenant>, AccountError> {
        ErasedAccountService::tenants(&*self.0, viewer).await
    }

    pub async fn tenants_capped(
        &self,
        viewer: &Viewer,
        search: Option<&str>,
        limit: usize,
    ) -> Result<Vec<AccountTenant>, AccountError> {
        ErasedAccountService::tenants_capped(&*self.0, viewer, search, limit).await
    }

    pub async fn find_member_tenant(
        &self,
        viewer: &Viewer,
        tenant: &str,
    ) -> Result<Option<AccountTenant>, AccountError> {
        ErasedAccountService::find_member_tenant(&*self.0, viewer, tenant).await
    }

    pub async fn select_tenant(&self, viewer: &Viewer, tenant: &str) -> Result<(), AccountError> {
        ErasedAccountService::select_tenant(&*self.0, viewer, tenant).await
    }

    pub async fn begin_totp(
        &self,
        viewer: &Viewer,
        password: &str,
    ) -> Result<PendingTotp, AccountError> {
        ErasedAccountService::begin_totp(&*self.0, viewer, password).await
    }

    pub async fn confirm_totp(&self, viewer: &Viewer, code: &str) -> Result<(), AccountError> {
        ErasedAccountService::confirm_totp(&*self.0, viewer, code).await
    }

    pub async fn disable_totp(
        &self,
        viewer: &Viewer,
        password: &str,
        code: &str,
    ) -> Result<(), AccountError> {
        ErasedAccountService::disable_totp(&*self.0, viewer, password, code).await
    }

    pub async fn confirm_password(
        &self,
        viewer: &Viewer,
        password: &str,
    ) -> Result<(), AccountError> {
        ErasedAccountService::confirm_password(&*self.0, viewer, password).await
    }

    pub async fn register(
        &self,
        account: NewAccount<'_>,
        source: Option<IpAddr>,
    ) -> Result<AccountPrincipal, AccountError> {
        ErasedAccountService::register(&*self.0, account, source).await
    }

    pub fn admin_ref(&self) -> Option<AccountAdminRef<'_>> {
        ErasedAccountService::admin_ref(&*self.0)
    }

    pub fn set_guard(&self, guard: &str) -> bool {
        ErasedAccountService::set_guard(&*self.0, guard)
    }

    pub fn clear_guard(&self, guard: &str) {
        ErasedAccountService::clear_guard(&*self.0, guard)
    }
}
