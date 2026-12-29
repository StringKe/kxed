//! Fly 后台 [`AccountService`] 统一身份适配器（登录、TOTP、会话戳核验、档案、改密、租户与注册）。

use super::fly_factors::map_totp_err;
use super::fly_tokens::{extract_profile_fields, map_identity_to_account_err};
use crate::identity::compat::{AuditActorStamp, is_constant_time_str_eq};
use crate::identity::model::User;
use crate::identity::service::IdentityHandle;
use crate::identity::tenancy::TenancyService;
use kxed_core::SecretString;
use kxed_livecell::fly::account::{
    AccountAdminRef, AccountCompliance, AccountError, AccountLogin, AccountPrincipal,
    AccountProfile, AccountService, AccountTenant, GuardBinding, NewAccount, PendingTotp,
};
use kxed_livecell::sdui::Viewer;
use parking_lot::RwLock;
use std::collections::BTreeSet;
use std::net::IpAddr;
use std::sync::Arc;

type AllowCheckFn = Arc<dyn Fn(&str, &Viewer, &str) -> bool + Send + Sync>;

/// 包装 [`IdentityHandle`] 与可选 [`TenancyService`] 的 Fly 后台账号适配器（实现 `AccountService` + `AccountAdmin`）。
#[derive(Clone)]
pub struct FlyIdentityAdapter {
    pub(super) handle: IdentityHandle,
    pub(super) tenancy: Option<TenancyService>,
    pub(super) realm_id: String,
    pub(super) guard: Arc<GuardBinding>,
    pub(super) protected_users: Arc<RwLock<BTreeSet<i64>>>,
    allow_check: Option<AllowCheckFn>,
}

impl FlyIdentityAdapter {
    pub fn new(handle: IdentityHandle) -> Self {
        let realm_id = handle.config().default_realm.clone();
        Self {
            handle,
            tenancy: None,
            realm_id,
            guard: Arc::new(GuardBinding::default()),
            protected_users: Arc::new(RwLock::new(BTreeSet::new())),
            allow_check: None,
        }
    }

    #[must_use]
    pub fn with_realm(mut self, realm_id: impl Into<String>) -> Self {
        self.realm_id = realm_id.into();
        self
    }

    #[must_use]
    pub fn with_tenancy(mut self, tenancy: TenancyService) -> Self {
        self.tenancy = Some(tenancy);
        self
    }

    #[must_use]
    pub fn with_protected_users(self, user_ids: impl IntoIterator<Item = i64>) -> Self {
        self.protected_users.write().extend(user_ids);
        self
    }

    #[must_use]
    pub fn with_allow_check(
        mut self,
        check: impl Fn(&str, &Viewer, &str) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.allow_check = Some(Arc::new(check));
        self
    }
}

impl AccountService for FlyIdentityAdapter {
    async fn login(
        &self,
        identifier: &str,
        password: &str,
        source: Option<IpAddr>,
    ) -> Result<AccountLogin, AccountError> {
        self.fly_login(identifier, password, source).await
    }

    async fn challenge(
        &self,
        principal: &AccountPrincipal,
        code: &str,
    ) -> Result<AccountPrincipal, AccountError> {
        self.fly_challenge(principal, code).await
    }

    async fn is_session_valid(
        &self,
        viewer: &Viewer,
        security_stamp: &str,
    ) -> Result<bool, AccountError> {
        let user_id = self.guard.account_id_of(viewer)?;
        let user = crate::identity::turn_cache::load_user(self.handle.store(), user_id)
            .await
            .map_err(map_identity_to_account_err)?;
        Ok(user.is_some_and(|u| {
            u.is_operable()
                && u.realm_id == self.realm_id
                && is_constant_time_str_eq(&u.security_stamp, security_stamp)
        }))
    }

    async fn allows(&self, panel: &str, viewer: &Viewer, path: &str) -> Result<bool, AccountError> {
        let user_id = match self.guard.account_id_of(viewer) {
            Ok(id) => id,
            Err(AccountError::Denied) => return Ok(false),
            Err(err) => return Err(err),
        };
        let user = crate::identity::turn_cache::load_user(self.handle.store(), user_id)
            .await
            .map_err(map_identity_to_account_err)?;
        if !user.is_some_and(|u| u.is_operable() && u.realm_id == self.realm_id) {
            return Ok(false);
        }
        Ok(self
            .allow_check
            .as_ref()
            .is_none_or(|f| f(panel, viewer, path)))
    }

    async fn profile(&self, viewer: &Viewer) -> Result<AccountProfile, AccountError> {
        let user_id = self.guard.account_id_of(viewer)?;
        let summary = self
            .handle
            .account_summary(user_id)
            .await
            .map_err(map_identity_to_account_err)?;
        if !summary.user.is_operable() {
            return Err(AccountError::NotFound);
        }
        let (primary, display_name, ids) =
            extract_profile_fields(&summary.user, &summary.identities);
        Ok(
            AccountProfile::with_identifier(primary, display_name, summary.totp_enabled)
                .with_identifiers(ids),
        )
    }

    async fn compliance_state(&self, viewer: &Viewer) -> Result<AccountCompliance, AccountError> {
        let user_id = self.guard.account_id_of(viewer)?;
        let summary = self
            .handle
            .account_summary(user_id)
            .await
            .map_err(map_identity_to_account_err)?;
        Ok(AccountCompliance {
            must_change_password: summary.is_must_rotate_password,
            totp_enabled: summary.totp_enabled,
        })
    }

    async fn requires_totp_enrollment(&self, viewer: &Viewer) -> Result<bool, AccountError> {
        let _ = self.guard.account_id_of(viewer)?;
        Ok(self.handle.runtime_overrides().require_mfa_all == Some(true))
    }

    async fn update_profile(
        &self,
        viewer: &Viewer,
        display_name: &str,
    ) -> Result<(), AccountError> {
        self.fly_update_profile(viewer, display_name).await
    }

    async fn change_password(
        &self,
        viewer: &Viewer,
        current: &str,
        password: &str,
    ) -> Result<(), AccountError> {
        let user_id = self.guard.account_id_of(viewer)?;
        let cur = SecretString::from(current.to_owned());
        let next = SecretString::from(password.to_owned());
        let actor = AuditActorStamp::new(Some(user_id), Some("employee"));
        self.handle
            .change_password(user_id, Some(&cur), &next, None, false, &actor)
            .await
            .map(|_| ())
            .map_err(map_identity_to_account_err)
    }

    async fn complete_forced_password_change(
        &self,
        viewer: &Viewer,
        password: &str,
    ) -> Result<(), AccountError> {
        let user_id = self.guard.account_id_of(viewer)?;
        let summary = self
            .handle
            .account_summary(user_id)
            .await
            .map_err(map_identity_to_account_err)?;
        if !summary.is_must_rotate_password {
            return Err(AccountError::Denied);
        }
        let next = SecretString::from(password.to_owned());
        let actor = AuditActorStamp::new(Some(user_id), Some("employee"));
        self.handle
            .change_password(user_id, None, &next, None, false, &actor)
            .await
            .map(|_| ())
            .map_err(map_identity_to_account_err)
    }

    async fn tenants(&self, viewer: &Viewer) -> Result<Vec<AccountTenant>, AccountError> {
        self.fly_tenants(viewer).await
    }

    async fn select_tenant(&self, viewer: &Viewer, tenant: &str) -> Result<(), AccountError> {
        self.fly_select_tenant(viewer, tenant).await
    }

    async fn begin_totp(
        &self,
        viewer: &Viewer,
        password: &str,
    ) -> Result<PendingTotp, AccountError> {
        let user_id = self.guard.account_id_of(viewer)?;
        self.verify_user_password(user_id, password).await?;
        self.handle
            .clear_failures_after_password(user_id)
            .await
            .map_err(map_identity_to_account_err)?;
        self.fly_begin_forced_totp(viewer).await
    }

    async fn begin_forced_totp(&self, viewer: &Viewer) -> Result<PendingTotp, AccountError> {
        self.fly_begin_forced_totp(viewer).await
    }

    async fn confirm_totp(&self, viewer: &Viewer, code: &str) -> Result<(), AccountError> {
        let user_id = self.guard.account_id_of(viewer)?;
        let actor = AuditActorStamp::new(Some(user_id), Some("employee"));
        self.handle
            .confirm_totp_enrollment(user_id, code, &actor)
            .await
            .map_err(map_totp_err)
    }

    async fn disable_totp(
        &self,
        viewer: &Viewer,
        password: &str,
        code: &str,
    ) -> Result<(), AccountError> {
        self.fly_disable_totp(viewer, password, code).await
    }

    async fn regenerate_recovery_codes(
        &self,
        viewer: &Viewer,
        code: &str,
    ) -> Result<Vec<String>, AccountError> {
        let user_id = self.guard.account_id_of(viewer)?;
        let actor = AuditActorStamp::new(Some(user_id), Some("employee"));
        self.handle
            .regenerate_recovery_codes(user_id, code, &actor)
            .await
            .map_err(map_totp_err)
    }

    async fn current_principal(
        &self,
        viewer: &Viewer,
    ) -> Result<Option<AccountPrincipal>, AccountError> {
        let user_id = self.guard.account_id_of(viewer)?;
        let user = crate::identity::turn_cache::load_user(self.handle.store(), user_id)
            .await
            .map_err(map_identity_to_account_err)?;
        Ok(user.filter(User::is_operable).map(|u| AccountPrincipal {
            subject: u.id.to_string(),
            security_stamp: u.security_stamp,
        }))
    }

    fn supports_password(&self) -> bool {
        self.handle.policy().credentials.password.enabled
    }

    async fn confirm_password(&self, viewer: &Viewer, password: &str) -> Result<(), AccountError> {
        let user_id = self.guard.account_id_of(viewer)?;
        self.verify_user_password(user_id, password).await?;
        self.handle
            .clear_failures_after_password(user_id)
            .await
            .map_err(map_identity_to_account_err)
    }

    async fn register(
        &self,
        account: NewAccount<'_>,
        source: Option<IpAddr>,
    ) -> Result<AccountPrincipal, AccountError> {
        self.fly_register(account, source).await
    }

    fn admin_ref(&self) -> Option<AccountAdminRef<'_>> {
        Some(AccountAdminRef::new(self))
    }

    fn set_guard(&self, guard: &str) -> bool {
        self.guard.set(guard)
    }

    fn clear_guard(&self, guard: &str) {
        self.guard.clear(guard);
    }
}
