use crate::fly::account::{
    AccountAdminRef, AccountCompliance, AccountError, AccountLogin, AccountPrincipal,
    AccountProfile, AccountService, AccountTenant, NewAccount, PendingTotp,
};
use crate::sdui::{ComponentFuture, Viewer};
use std::net::IpAddr;

type AccountFuture<'a, T> = ComponentFuture<'a, Result<T, AccountError>>;

/// 返回 `impl Future` 的 trait 不能做成 trait object，宿主 adapter 经这一层装箱持有账户 service。
pub(super) trait ErasedAccountService: Send + Sync + 'static {
    fn login<'a>(
        &'a self,
        identifier: &'a str,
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
    fn compliance_state<'a>(&'a self, viewer: &'a Viewer) -> AccountFuture<'a, AccountCompliance>;
    fn requires_totp_enrollment<'a>(&'a self, viewer: &'a Viewer) -> AccountFuture<'a, bool>;
    fn update_profile<'a>(&'a self, viewer: &'a Viewer, name: &'a str) -> AccountFuture<'a, ()>;
    fn change_password<'a>(
        &'a self,
        viewer: &'a Viewer,
        current: &'a str,
        password: &'a str,
    ) -> AccountFuture<'a, ()>;
    fn complete_forced_password_change<'a>(
        &'a self,
        viewer: &'a Viewer,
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
    fn begin_forced_totp<'a>(&'a self, viewer: &'a Viewer) -> AccountFuture<'a, PendingTotp>;
    fn confirm_totp<'a>(&'a self, viewer: &'a Viewer, code: &'a str) -> AccountFuture<'a, ()>;
    fn disable_totp<'a>(
        &'a self,
        viewer: &'a Viewer,
        password: &'a str,
        code: &'a str,
    ) -> AccountFuture<'a, ()>;
    fn regenerate_recovery_codes<'a>(
        &'a self,
        viewer: &'a Viewer,
        code: &'a str,
    ) -> AccountFuture<'a, Vec<String>>;
    fn current_principal<'a>(
        &'a self,
        viewer: &'a Viewer,
    ) -> AccountFuture<'a, Option<AccountPrincipal>>;
    fn supports_password(&self) -> bool;
    fn confirm_password<'a>(
        &'a self,
        viewer: &'a Viewer,
        password: &'a str,
    ) -> AccountFuture<'a, ()>;
    fn confirm_reauth<'a>(
        &'a self,
        viewer: &'a Viewer,
        factor: &'a str,
        proof: &'a str,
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
        identifier: &'a str,
        password: &'a str,
        source: Option<IpAddr>,
    ) -> AccountFuture<'a, AccountLogin> {
        Box::pin(AccountService::login(self, identifier, password, source))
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

    fn compliance_state<'a>(&'a self, viewer: &'a Viewer) -> AccountFuture<'a, AccountCompliance> {
        Box::pin(AccountService::compliance_state(self, viewer))
    }

    fn requires_totp_enrollment<'a>(&'a self, viewer: &'a Viewer) -> AccountFuture<'a, bool> {
        Box::pin(AccountService::requires_totp_enrollment(self, viewer))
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

    fn complete_forced_password_change<'a>(
        &'a self,
        viewer: &'a Viewer,
        password: &'a str,
    ) -> AccountFuture<'a, ()> {
        Box::pin(AccountService::complete_forced_password_change(
            self, viewer, password,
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

    fn begin_forced_totp<'a>(&'a self, viewer: &'a Viewer) -> AccountFuture<'a, PendingTotp> {
        Box::pin(AccountService::begin_forced_totp(self, viewer))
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

    fn regenerate_recovery_codes<'a>(
        &'a self,
        viewer: &'a Viewer,
        code: &'a str,
    ) -> AccountFuture<'a, Vec<String>> {
        Box::pin(AccountService::regenerate_recovery_codes(
            self, viewer, code,
        ))
    }

    fn current_principal<'a>(
        &'a self,
        viewer: &'a Viewer,
    ) -> AccountFuture<'a, Option<AccountPrincipal>> {
        Box::pin(AccountService::current_principal(self, viewer))
    }

    fn supports_password(&self) -> bool {
        AccountService::supports_password(self)
    }

    fn confirm_password<'a>(
        &'a self,
        viewer: &'a Viewer,
        password: &'a str,
    ) -> AccountFuture<'a, ()> {
        Box::pin(AccountService::confirm_password(self, viewer, password))
    }

    fn confirm_reauth<'a>(
        &'a self,
        viewer: &'a Viewer,
        factor: &'a str,
        proof: &'a str,
    ) -> AccountFuture<'a, ()> {
        Box::pin(AccountService::confirm_reauth(self, viewer, factor, proof))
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
