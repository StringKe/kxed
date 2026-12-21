use super::AccountService;
use crate::fly::account::{
    AccountAdminRef, AccountCompliance, AccountError, AccountLogin, AccountPrincipal,
    AccountProfile, AccountTenant, NewAccount, PendingTotp,
};
use crate::sdui::Viewer;
use std::future::Future;
use std::net::IpAddr;
use std::sync::Arc;

/// 账户 service 同时交给 `FlyAccounts` 与应用自己的 handler 时传它的 `Arc`。
impl<S: AccountService> AccountService for Arc<S> {
    fn login(
        &self,
        identifier: &str,
        password: &str,
        source: Option<IpAddr>,
    ) -> impl Future<Output = Result<AccountLogin, AccountError>> + Send {
        S::login(self, identifier, password, source)
    }

    fn challenge(
        &self,
        principal: &AccountPrincipal,
        code: &str,
    ) -> impl Future<Output = Result<AccountPrincipal, AccountError>> + Send {
        S::challenge(self, principal, code)
    }

    fn is_session_valid(
        &self,
        viewer: &Viewer,
        security_stamp: &str,
    ) -> impl Future<Output = Result<bool, AccountError>> + Send {
        S::is_session_valid(self, viewer, security_stamp)
    }

    fn allows(
        &self,
        panel: &str,
        viewer: &Viewer,
        path: &str,
    ) -> impl Future<Output = Result<bool, AccountError>> + Send {
        S::allows(self, panel, viewer, path)
    }

    fn profile(
        &self,
        viewer: &Viewer,
    ) -> impl Future<Output = Result<AccountProfile, AccountError>> + Send {
        S::profile(self, viewer)
    }

    fn compliance_state(
        &self,
        viewer: &Viewer,
    ) -> impl Future<Output = Result<AccountCompliance, AccountError>> + Send {
        S::compliance_state(self, viewer)
    }

    fn requires_totp_enrollment(
        &self,
        viewer: &Viewer,
    ) -> impl Future<Output = Result<bool, AccountError>> + Send {
        S::requires_totp_enrollment(self, viewer)
    }

    fn update_profile(
        &self,
        viewer: &Viewer,
        display_name: &str,
    ) -> impl Future<Output = Result<(), AccountError>> + Send {
        S::update_profile(self, viewer, display_name)
    }

    fn change_password(
        &self,
        viewer: &Viewer,
        current: &str,
        password: &str,
    ) -> impl Future<Output = Result<(), AccountError>> + Send {
        S::change_password(self, viewer, current, password)
    }

    fn complete_forced_password_change(
        &self,
        viewer: &Viewer,
        password: &str,
    ) -> impl Future<Output = Result<(), AccountError>> + Send {
        S::complete_forced_password_change(self, viewer, password)
    }

    fn tenants(
        &self,
        viewer: &Viewer,
    ) -> impl Future<Output = Result<Vec<AccountTenant>, AccountError>> + Send {
        S::tenants(self, viewer)
    }

    fn tenants_capped(
        &self,
        viewer: &Viewer,
        search: Option<&str>,
        limit: usize,
    ) -> impl Future<Output = Result<Vec<AccountTenant>, AccountError>> + Send {
        S::tenants_capped(self, viewer, search, limit)
    }

    fn find_member_tenant(
        &self,
        viewer: &Viewer,
        tenant: &str,
    ) -> impl Future<Output = Result<Option<AccountTenant>, AccountError>> + Send {
        S::find_member_tenant(self, viewer, tenant)
    }

    fn select_tenant(
        &self,
        viewer: &Viewer,
        tenant: &str,
    ) -> impl Future<Output = Result<(), AccountError>> + Send {
        S::select_tenant(self, viewer, tenant)
    }

    fn begin_totp(
        &self,
        viewer: &Viewer,
        password: &str,
    ) -> impl Future<Output = Result<PendingTotp, AccountError>> + Send {
        S::begin_totp(self, viewer, password)
    }

    fn begin_forced_totp(
        &self,
        viewer: &Viewer,
    ) -> impl Future<Output = Result<PendingTotp, AccountError>> + Send {
        S::begin_forced_totp(self, viewer)
    }

    fn confirm_totp(
        &self,
        viewer: &Viewer,
        code: &str,
    ) -> impl Future<Output = Result<(), AccountError>> + Send {
        S::confirm_totp(self, viewer, code)
    }

    fn disable_totp(
        &self,
        viewer: &Viewer,
        password: &str,
        code: &str,
    ) -> impl Future<Output = Result<(), AccountError>> + Send {
        S::disable_totp(self, viewer, password, code)
    }

    fn regenerate_recovery_codes(
        &self,
        viewer: &Viewer,
        code: &str,
    ) -> impl Future<Output = Result<Vec<String>, AccountError>> + Send {
        S::regenerate_recovery_codes(self, viewer, code)
    }

    fn current_principal(
        &self,
        viewer: &Viewer,
    ) -> impl Future<Output = Result<Option<AccountPrincipal>, AccountError>> + Send {
        S::current_principal(self, viewer)
    }

    fn supports_password(&self) -> bool {
        S::supports_password(self)
    }

    fn confirm_password(
        &self,
        viewer: &Viewer,
        password: &str,
    ) -> impl Future<Output = Result<(), AccountError>> + Send {
        S::confirm_password(self, viewer, password)
    }

    fn confirm_reauth(
        &self,
        viewer: &Viewer,
        factor: &str,
        proof: &str,
    ) -> impl Future<Output = Result<(), AccountError>> + Send {
        S::confirm_reauth(self, viewer, factor, proof)
    }

    fn register(
        &self,
        account: NewAccount<'_>,
        source: Option<IpAddr>,
    ) -> impl Future<Output = Result<AccountPrincipal, AccountError>> + Send {
        S::register(self, account, source)
    }

    fn admin_ref(&self) -> Option<AccountAdminRef<'_>> {
        S::admin_ref(self)
    }

    fn set_guard(&self, guard: &str) -> bool {
        S::set_guard(self, guard)
    }

    fn clear_guard(&self, guard: &str) {
        S::clear_guard(self, guard)
    }
}
