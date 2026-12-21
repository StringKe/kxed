mod erased;

use super::service::AccountService;
use super::{
    AccountAdminRef, AccountCompliance, AccountError, AccountLogin, AccountPrincipal,
    AccountProfile, AccountTenant, NewAccount, PendingTotp,
};
use crate::sdui::Viewer;
use erased::ErasedAccountService;
use std::net::IpAddr;
use std::sync::Arc;

/// 装箱后的账户 service，`FlyAccounts` 持有它；方法与 [`AccountService`] 一一对应。
#[derive(Clone)]
pub struct SharedAccountService(Arc<dyn ErasedAccountService>);

impl SharedAccountService {
    pub fn new(service: impl AccountService) -> Self {
        Self(Arc::new(service))
    }

    pub async fn login(
        &self,
        identifier: &str,
        password: &str,
        source: Option<IpAddr>,
    ) -> Result<AccountLogin, AccountError> {
        ErasedAccountService::login(&*self.0, identifier, password, source).await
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

    pub async fn compliance_state(
        &self,
        viewer: &Viewer,
    ) -> Result<AccountCompliance, AccountError> {
        ErasedAccountService::compliance_state(&*self.0, viewer).await
    }

    pub async fn requires_totp_enrollment(&self, viewer: &Viewer) -> Result<bool, AccountError> {
        ErasedAccountService::requires_totp_enrollment(&*self.0, viewer).await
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

    pub async fn complete_forced_password_change(
        &self,
        viewer: &Viewer,
        password: &str,
    ) -> Result<(), AccountError> {
        ErasedAccountService::complete_forced_password_change(&*self.0, viewer, password).await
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

    pub async fn begin_forced_totp(&self, viewer: &Viewer) -> Result<PendingTotp, AccountError> {
        ErasedAccountService::begin_forced_totp(&*self.0, viewer).await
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

    pub async fn regenerate_recovery_codes(
        &self,
        viewer: &Viewer,
        code: &str,
    ) -> Result<Vec<String>, AccountError> {
        ErasedAccountService::regenerate_recovery_codes(&*self.0, viewer, code).await
    }

    pub async fn current_principal(
        &self,
        viewer: &Viewer,
    ) -> Result<Option<AccountPrincipal>, AccountError> {
        ErasedAccountService::current_principal(&*self.0, viewer).await
    }

    pub fn supports_password(&self) -> bool {
        ErasedAccountService::supports_password(&*self.0)
    }

    pub async fn confirm_password(
        &self,
        viewer: &Viewer,
        password: &str,
    ) -> Result<(), AccountError> {
        ErasedAccountService::confirm_password(&*self.0, viewer, password).await
    }

    pub async fn confirm_reauth(
        &self,
        viewer: &Viewer,
        factor: &str,
        proof: &str,
    ) -> Result<(), AccountError> {
        ErasedAccountService::confirm_reauth(&*self.0, viewer, factor, proof).await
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
