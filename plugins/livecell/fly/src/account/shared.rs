use super::service::{AccountFuture, AccountService};
use super::{
    AccountChallenge, AccountLogin, AccountPrincipal, AccountProfile, AccountTenant, TotpEnrollment,
};
use kxed_livecell_sdui::Viewer;
use std::net::IpAddr;
use std::sync::Arc;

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
        challenge: &'a AccountChallenge,
        code: &'a str,
    ) -> AccountFuture<'a, AccountPrincipal>;
    fn session_valid<'a>(&'a self, viewer: &'a Viewer, stamp: &'a str) -> AccountFuture<'a, bool>;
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
    fn select_tenant<'a>(&'a self, viewer: &'a Viewer, tenant: &'a str) -> AccountFuture<'a, ()>;
    fn begin_totp<'a>(
        &'a self,
        viewer: &'a Viewer,
        password: &'a str,
    ) -> AccountFuture<'a, TotpEnrollment>;
    fn confirm_totp<'a>(&'a self, viewer: &'a Viewer, code: &'a str) -> AccountFuture<'a, ()>;
    fn disable_totp<'a>(
        &'a self,
        viewer: &'a Viewer,
        password: &'a str,
        code: &'a str,
    ) -> AccountFuture<'a, ()>;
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
        challenge: &'a AccountChallenge,
        code: &'a str,
    ) -> AccountFuture<'a, AccountPrincipal> {
        Box::pin(AccountService::challenge(self, challenge, code))
    }

    fn session_valid<'a>(&'a self, viewer: &'a Viewer, stamp: &'a str) -> AccountFuture<'a, bool> {
        Box::pin(AccountService::session_valid(self, viewer, stamp))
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

    fn select_tenant<'a>(&'a self, viewer: &'a Viewer, tenant: &'a str) -> AccountFuture<'a, ()> {
        Box::pin(AccountService::select_tenant(self, viewer, tenant))
    }

    fn begin_totp<'a>(
        &'a self,
        viewer: &'a Viewer,
        password: &'a str,
    ) -> AccountFuture<'a, TotpEnrollment> {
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
}

/// 装箱后的账户 service，`FlyAccounts` 持有它；方法与 [`AccountService`] 一一对应。
#[derive(Clone)]
pub struct SharedAccountService(Arc<dyn ErasedAccountService>);

impl SharedAccountService {
    pub fn new(service: impl AccountService) -> Self {
        Self(Arc::new(service))
    }

    pub fn login<'a>(
        &'a self,
        username: &'a str,
        password: &'a str,
        source: Option<IpAddr>,
    ) -> AccountFuture<'a, AccountLogin> {
        ErasedAccountService::login(&*self.0, username, password, source)
    }

    pub fn challenge<'a>(
        &'a self,
        challenge: &'a AccountChallenge,
        code: &'a str,
    ) -> AccountFuture<'a, AccountPrincipal> {
        ErasedAccountService::challenge(&*self.0, challenge, code)
    }

    pub fn session_valid<'a>(
        &'a self,
        viewer: &'a Viewer,
        stamp: &'a str,
    ) -> AccountFuture<'a, bool> {
        ErasedAccountService::session_valid(&*self.0, viewer, stamp)
    }

    pub fn allows<'a>(
        &'a self,
        panel: &'a str,
        viewer: &'a Viewer,
        path: &'a str,
    ) -> AccountFuture<'a, bool> {
        ErasedAccountService::allows(&*self.0, panel, viewer, path)
    }

    pub fn profile<'a>(&'a self, viewer: &'a Viewer) -> AccountFuture<'a, AccountProfile> {
        ErasedAccountService::profile(&*self.0, viewer)
    }

    pub fn update_profile<'a>(
        &'a self,
        viewer: &'a Viewer,
        name: &'a str,
    ) -> AccountFuture<'a, ()> {
        ErasedAccountService::update_profile(&*self.0, viewer, name)
    }

    pub fn change_password<'a>(
        &'a self,
        viewer: &'a Viewer,
        current: &'a str,
        password: &'a str,
    ) -> AccountFuture<'a, ()> {
        ErasedAccountService::change_password(&*self.0, viewer, current, password)
    }

    pub fn tenants<'a>(&'a self, viewer: &'a Viewer) -> AccountFuture<'a, Vec<AccountTenant>> {
        ErasedAccountService::tenants(&*self.0, viewer)
    }

    pub fn select_tenant<'a>(
        &'a self,
        viewer: &'a Viewer,
        tenant: &'a str,
    ) -> AccountFuture<'a, ()> {
        ErasedAccountService::select_tenant(&*self.0, viewer, tenant)
    }

    pub fn begin_totp<'a>(
        &'a self,
        viewer: &'a Viewer,
        password: &'a str,
    ) -> AccountFuture<'a, TotpEnrollment> {
        ErasedAccountService::begin_totp(&*self.0, viewer, password)
    }

    pub fn confirm_totp<'a>(&'a self, viewer: &'a Viewer, code: &'a str) -> AccountFuture<'a, ()> {
        ErasedAccountService::confirm_totp(&*self.0, viewer, code)
    }

    pub fn disable_totp<'a>(
        &'a self,
        viewer: &'a Viewer,
        password: &'a str,
        code: &'a str,
    ) -> AccountFuture<'a, ()> {
        ErasedAccountService::disable_totp(&*self.0, viewer, password, code)
    }
}
