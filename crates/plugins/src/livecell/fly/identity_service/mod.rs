//! 基于四表统一身份内核（[`IdentityHandle`] + [`TenancyService`]）的 Fly 账户服务适配器。
//! 补齐 Fly 后台语义：租户级会话/面板核验、首次强制改密、Cedar 成员同步钩子及事务内连带删号。

mod admin;
mod mapping;
#[cfg(feature = "livecell-fly-seaorm")]
mod sql_tx;

use mapping::map_identity_err;

#[cfg(all(feature = "livecell-fly-seaorm", feature = "seaorm-migration"))]
pub use sql_tx::identity_migrations_for;
#[cfg(feature = "livecell-fly-seaorm")]
pub use sql_tx::{fly_identity_config, identity_tables_from};

use crate::identity::{FlyIdentityAdapter, IdentityHandle, TenancyService};
use kxed_livecell::fly::account::{
    AccountAdminRef, AccountCompliance, AccountError, AccountLogin, AccountPrincipal,
    AccountProfile, AccountService, AccountTenant, GuardBinding, MembershipChange,
    MembershipSyncHook, NewAccount, PendingTotp,
};
use kxed_livecell::sdui::Viewer;
use std::net::IpAddr;
use std::sync::Arc;

/// 统一身份底座上的 Fly 账户服务，同时实现 [`AccountService`] 与 [`AccountAdmin`]。
#[derive(Clone)]
pub struct FlyIdentityService {
    pub(super) adapter: FlyIdentityAdapter,
    pub(super) handle: IdentityHandle,
    pub(super) tenancy: Option<TenancyService>,
    pub(super) realm_id: String,
    pub(super) guard: Arc<GuardBinding>,
    pub(super) force_password_change_on_reset: bool,
    pub(super) membership_hook: Option<Arc<dyn MembershipSyncHook>>,
    #[cfg(feature = "livecell-fly-seaorm")]
    sql: Option<Arc<sql_tx::SqlIdentityCtx>>,
}

impl FlyIdentityService {
    pub fn new(
        handle: IdentityHandle,
        realm_id: impl Into<String>,
        tenancy: Option<TenancyService>,
    ) -> Self {
        let realm_id = realm_id.into();
        let mut adapter = FlyIdentityAdapter::new(handle.clone()).with_realm(realm_id.clone());
        if let Some(ref svc) = tenancy {
            adapter = adapter.with_tenancy(svc.clone());
        }
        Self {
            adapter,
            handle,
            tenancy,
            realm_id,
            guard: Arc::new(GuardBinding::default()),
            force_password_change_on_reset: false,
            membership_hook: None,
            #[cfg(feature = "livecell-fly-seaorm")]
            sql: None,
        }
    }

    #[must_use]
    pub fn with_force_password_change_on_reset(mut self, enabled: bool) -> Self {
        self.force_password_change_on_reset = enabled;
        self
    }

    #[must_use]
    pub fn with_membership_hook(mut self, hook: Arc<dyn MembershipSyncHook>) -> Self {
        self.membership_hook = Some(hook);
        self
    }

    pub fn handle(&self) -> &IdentityHandle {
        &self.handle
    }

    pub fn tenancy(&self) -> Option<&TenancyService> {
        self.tenancy.as_ref()
    }

    pub fn realm_id(&self) -> &str {
        &self.realm_id
    }

    pub(super) async fn notify_membership(&self, change: MembershipChange) {
        crate::auth::invalidate_turn_auth_caches();
        if let Some(hook) = &self.membership_hook {
            hook.on_change(change).await;
        }
    }

    async fn is_tenant_member(&self, user_id: i64, tenant: &str) -> Result<bool, AccountError> {
        let Some(ref tenancy) = self.tenancy else {
            return Ok(true);
        };
        let active = tenancy
            .find_tenant(tenant)
            .await
            .map_err(map_identity_err)?
            .is_some_and(|t| crate::identity::is_tenant_active(&t));
        if !active {
            return Ok(false);
        }
        let role = tenancy
            .find_role(tenant, user_id)
            .await
            .map_err(map_identity_err)?;
        Ok(role.is_some())
    }
}

impl AccountService for FlyIdentityService {
    async fn login(
        &self,
        identifier: &str,
        password: &str,
        source: Option<IpAddr>,
    ) -> Result<AccountLogin, AccountError> {
        let effective = source.or(Some(IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED)));
        self.adapter.login(identifier, password, effective).await
    }

    async fn challenge(
        &self,
        principal: &AccountPrincipal,
        code: &str,
    ) -> Result<AccountPrincipal, AccountError> {
        if let Ok(user_id) = principal.subject.parse::<i64>() {
            self.handle
                .rate_limiter
                .check_login_attempt(None, "fly:totp", Some(user_id))
                .map_err(map_identity_err)?;
        }
        self.adapter.challenge(principal, code).await
    }

    /// 每次请求与 WebSocket 帧核验：安全戳变更或被移出当前租户时，既有会话立即失效。
    async fn is_session_valid(
        &self,
        viewer: &Viewer,
        security_stamp: &str,
    ) -> Result<bool, AccountError> {
        let Ok(user_id) = self.guard.account_id_of(viewer) else {
            return Ok(false);
        };
        if !self
            .adapter
            .is_session_valid(viewer, security_stamp)
            .await?
        {
            return Ok(false);
        }
        match viewer.tenant() {
            Some(tenant) => self.is_tenant_member(user_id, tenant).await,
            None => Ok(true),
        }
    }

    /// Panel 只对未停用且仍是所选租户成员的 viewer 开放（无租户扩展时仅核验活跃主体）。
    async fn allows(&self, panel: &str, viewer: &Viewer, path: &str) -> Result<bool, AccountError> {
        let Ok(user_id) = self.guard.account_id_of(viewer) else {
            return Ok(false);
        };
        if !self.adapter.allows(panel, viewer, path).await? {
            return Ok(false);
        }
        if self.tenancy.is_some() {
            let Some(tenant) = viewer.tenant() else {
                return Ok(false);
            };
            return self.is_tenant_member(user_id, tenant).await;
        }
        Ok(true)
    }

    async fn profile(&self, viewer: &Viewer) -> Result<AccountProfile, AccountError> {
        self.adapter.profile(viewer).await
    }

    async fn compliance_state(&self, viewer: &Viewer) -> Result<AccountCompliance, AccountError> {
        self.adapter.compliance_state(viewer).await
    }

    async fn requires_totp_enrollment(&self, viewer: &Viewer) -> Result<bool, AccountError> {
        self.adapter.requires_totp_enrollment(viewer).await
    }

    async fn update_profile(
        &self,
        viewer: &Viewer,
        display_name: &str,
    ) -> Result<(), AccountError> {
        self.adapter.update_profile(viewer, display_name).await
    }

    async fn change_password(
        &self,
        viewer: &Viewer,
        current: &str,
        password: &str,
    ) -> Result<(), AccountError> {
        self.adapter
            .change_password(viewer, current, password)
            .await
    }

    async fn complete_forced_password_change(
        &self,
        viewer: &Viewer,
        password: &str,
    ) -> Result<(), AccountError> {
        self.adapter
            .complete_forced_password_change(viewer, password)
            .await
    }

    async fn tenants(&self, viewer: &Viewer) -> Result<Vec<AccountTenant>, AccountError> {
        self.adapter.tenants(viewer).await
    }

    async fn select_tenant(&self, viewer: &Viewer, tenant: &str) -> Result<(), AccountError> {
        self.adapter.select_tenant(viewer, tenant).await
    }

    async fn begin_totp(
        &self,
        viewer: &Viewer,
        password: &str,
    ) -> Result<PendingTotp, AccountError> {
        self.adapter.begin_totp(viewer, password).await
    }

    async fn begin_forced_totp(&self, viewer: &Viewer) -> Result<PendingTotp, AccountError> {
        self.adapter.begin_forced_totp(viewer).await
    }

    async fn confirm_totp(&self, viewer: &Viewer, code: &str) -> Result<(), AccountError> {
        self.adapter.confirm_totp(viewer, code).await
    }

    async fn disable_totp(
        &self,
        viewer: &Viewer,
        password: &str,
        code: &str,
    ) -> Result<(), AccountError> {
        self.adapter.disable_totp(viewer, password, code).await
    }

    async fn regenerate_recovery_codes(
        &self,
        viewer: &Viewer,
        code: &str,
    ) -> Result<Vec<String>, AccountError> {
        self.adapter.regenerate_recovery_codes(viewer, code).await
    }

    async fn current_principal(
        &self,
        viewer: &Viewer,
    ) -> Result<Option<AccountPrincipal>, AccountError> {
        self.adapter.current_principal(viewer).await
    }

    fn supports_password(&self) -> bool {
        self.adapter.supports_password()
    }

    async fn confirm_password(&self, viewer: &Viewer, password: &str) -> Result<(), AccountError> {
        self.adapter.confirm_password(viewer, password).await
    }

    async fn register(
        &self,
        account: NewAccount<'_>,
        source: Option<IpAddr>,
    ) -> Result<AccountPrincipal, AccountError> {
        let effective = source.or(Some(IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED)));
        if !kxed_livecell::fly::account::is_valid_account_name(account.username)
            || !kxed_livecell::fly::account::is_valid_account_name(account.display_name)
        {
            self.handle
                .rate_limiter
                .check_login_attempt(
                    effective,
                    &format!("fly:invalid:{}", account.username),
                    None,
                )
                .map_err(map_identity_err)?;
            return Err(AccountError::InvalidName);
        }
        let username = crate::identity::normalize::normalize_identifier(
            &crate::identity::IdentityType::Username,
            account.username,
        )
        .map_err(map_identity_err)?;
        let normalized = NewAccount {
            username: &username.key,
            display_name: account.display_name,
            password: account.password,
        };
        self.adapter.register(normalized, effective).await
    }

    fn admin_ref(&self) -> Option<AccountAdminRef<'_>> {
        Some(AccountAdminRef::new(self))
    }

    fn set_guard(&self, guard: &str) -> bool {
        self.guard.set(guard) && self.adapter.set_guard(guard)
    }

    fn clear_guard(&self, guard: &str) {
        self.guard.clear(guard);
        self.adapter.clear_guard(guard);
    }
}
