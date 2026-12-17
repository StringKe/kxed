use super::SeaOrmAccountService;
use crate::fly::account::{
    AccountAdminRef, AccountCompliance, AccountError, AccountLogin, AccountPrincipal,
    AccountProfile, AccountService, AccountTenant, NewAccount, PendingTotp,
};
use crate::sdui::Viewer;
use std::net::IpAddr;

impl AccountService for SeaOrmAccountService {
    async fn login(
        &self,
        identifier: &str,
        password: &str,
        source: Option<IpAddr>,
    ) -> Result<AccountLogin, AccountError> {
        self.sign_in(identifier, password, source).await
    }

    async fn challenge(
        &self,
        principal: &AccountPrincipal,
        code: &str,
    ) -> Result<AccountPrincipal, AccountError> {
        self.two_factor(principal, code).await
    }

    async fn is_session_valid(
        &self,
        viewer: &Viewer,
        security_stamp: &str,
    ) -> Result<bool, AccountError> {
        self.is_stamp_current(viewer, security_stamp).await
    }

    /// 已选租户且仍是其成员即放行；按 Panel 或路径细分权限的应用自己实现 `AccountService`。
    async fn allows(
        &self,
        _panel: &str,
        viewer: &Viewer,
        _path: &str,
    ) -> Result<bool, AccountError> {
        self.member(viewer).await
    }

    async fn profile(&self, viewer: &Viewer) -> Result<AccountProfile, AccountError> {
        self.read_profile(viewer).await
    }

    async fn compliance_state(&self, viewer: &Viewer) -> Result<AccountCompliance, AccountError> {
        self.read_compliance(viewer).await
    }

    async fn update_profile(
        &self,
        viewer: &Viewer,
        display_name: &str,
    ) -> Result<(), AccountError> {
        self.rename(viewer, display_name).await
    }

    async fn change_password(
        &self,
        viewer: &Viewer,
        current: &str,
        password: &str,
    ) -> Result<(), AccountError> {
        self.replace_password(viewer, current, password).await
    }

    async fn complete_forced_password_change(
        &self,
        viewer: &Viewer,
        password: &str,
    ) -> Result<(), AccountError> {
        self.complete_forced_password(viewer, password).await
    }

    async fn tenants(&self, viewer: &Viewer) -> Result<Vec<AccountTenant>, AccountError> {
        self.memberships(viewer).await
    }

    async fn tenants_capped(
        &self,
        viewer: &Viewer,
        search: Option<&str>,
        limit: usize,
    ) -> Result<Vec<AccountTenant>, AccountError> {
        self.memberships_capped(viewer, search, limit).await
    }

    async fn find_member_tenant(
        &self,
        viewer: &Viewer,
        tenant: &str,
    ) -> Result<Option<AccountTenant>, AccountError> {
        self.membership(viewer, tenant).await
    }

    async fn select_tenant(&self, viewer: &Viewer, tenant: &str) -> Result<(), AccountError> {
        self.switch_tenant(viewer, tenant).await
    }

    async fn begin_totp(
        &self,
        viewer: &Viewer,
        password: &str,
    ) -> Result<PendingTotp, AccountError> {
        self.start_totp(viewer, password).await
    }

    async fn begin_forced_totp(&self, viewer: &Viewer) -> Result<PendingTotp, AccountError> {
        self.start_forced_totp(viewer).await
    }

    async fn confirm_totp(&self, viewer: &Viewer, code: &str) -> Result<(), AccountError> {
        self.activate_totp(viewer, code).await
    }

    async fn disable_totp(
        &self,
        viewer: &Viewer,
        password: &str,
        code: &str,
    ) -> Result<(), AccountError> {
        self.remove_totp(viewer, password, code).await
    }

    async fn regenerate_recovery_codes(
        &self,
        viewer: &Viewer,
        code: &str,
    ) -> Result<Vec<String>, AccountError> {
        self.regenerate_codes(viewer, code).await
    }

    async fn current_principal(
        &self,
        viewer: &Viewer,
    ) -> Result<Option<AccountPrincipal>, AccountError> {
        self.current_principal_of(viewer).await
    }

    async fn confirm_password(&self, viewer: &Viewer, password: &str) -> Result<(), AccountError> {
        self.recheck_password(self.user_id(viewer)?, password).await
    }

    async fn register(
        &self,
        account: NewAccount<'_>,
        source: Option<IpAddr>,
    ) -> Result<AccountPrincipal, AccountError> {
        Self::register(self, account, source).await
    }

    fn admin_ref(&self) -> Option<AccountAdminRef<'_>> {
        Some(AccountAdminRef::new(self))
    }

    /// 按 viewer 读写账户的方法从此只认这个 guard 的 viewer，别的 guard 的 viewer 是 `Denied`。
    fn set_guard(&self, guard: &str) -> bool {
        self.guard.set(guard)
    }

    fn clear_guard(&self, guard: &str) {
        self.guard.clear(guard)
    }
}
