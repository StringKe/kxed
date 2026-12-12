use kxed_livecell::fly::account::{
    AccountError, AccountPrincipal, AccountProfile, AccountService, AccountTenant,
};
use kxed_livecell::{LiveComponent, RenderCtx, RenderSink, Viewer};
use std::sync::Mutex;

/// 零密码外部 SSO 账户服务：仅实现核心会话与资料方法，完全不实现密码与内置 TOTP 方法。
pub(super) struct SsoAccountService {
    display_name: Mutex<String>,
}

impl SsoAccountService {
    pub(super) fn new() -> Self {
        Self {
            display_name: Mutex::new("Alice SSO".to_owned()),
        }
    }

    fn is_member(tenant: &str) -> bool {
        matches!(tenant, "alpha" | "beta")
    }
}

impl AccountService for SsoAccountService {
    async fn is_session_valid(&self, viewer: &Viewer, stamp: &str) -> Result<bool, AccountError> {
        Ok(viewer.subject() == Some("alice-sso")
            && stamp == "stamp-1"
            && viewer.tenant().is_none_or(Self::is_member))
    }

    async fn allows(&self, _: &str, viewer: &Viewer, _: &str) -> Result<bool, AccountError> {
        Ok(viewer.subject() == Some("alice-sso"))
    }

    async fn profile(&self, viewer: &Viewer) -> Result<AccountProfile, AccountError> {
        if viewer.subject() != Some("alice-sso") {
            return Err(AccountError::Denied);
        }
        Ok(AccountProfile::with_identifier(
            "alice@example.com",
            self.display_name.lock().unwrap().clone(),
            false,
        ))
    }

    async fn update_profile(
        &self,
        viewer: &Viewer,
        display_name: &str,
    ) -> Result<(), AccountError> {
        if viewer.subject() != Some("alice-sso") {
            return Err(AccountError::Denied);
        }
        *self.display_name.lock().unwrap() = display_name.to_owned();
        Ok(())
    }

    async fn tenants(&self, viewer: &Viewer) -> Result<Vec<AccountTenant>, AccountError> {
        if viewer.subject() != Some("alice-sso") {
            return Err(AccountError::Denied);
        }
        Ok(vec![
            AccountTenant {
                id: "alpha".to_owned(),
                name: "Alpha Workspace".to_owned(),
            },
            AccountTenant {
                id: "beta".to_owned(),
                name: "Beta Workspace".to_owned(),
            },
        ])
    }

    async fn select_tenant(&self, viewer: &Viewer, tenant: &str) -> Result<(), AccountError> {
        if viewer.subject() != Some("alice-sso") {
            return Err(AccountError::Denied);
        }
        if Self::is_member(tenant) {
            Ok(())
        } else {
            Err(AccountError::NotMember)
        }
    }

    fn supports_password(&self) -> bool {
        false
    }

    async fn confirm_reauth(
        &self,
        viewer: &Viewer,
        factor: &str,
        proof: &str,
    ) -> Result<(), AccountError> {
        if viewer.subject() != Some("alice-sso") {
            return Err(AccountError::Denied);
        }
        match factor {
            "otp" if proof == "123456" => Ok(()),
            "otp" => Err(AccountError::InvalidCredentials),
            _ => Err(AccountError::Denied),
        }
    }
}

/// 外部登录但可选接入 Fly 内置 TOTP 二步挑战的账户服务。
pub(super) struct ChallengeSsoService {
    inner: SsoAccountService,
    expected_code: &'static str,
}

impl ChallengeSsoService {
    pub(super) fn new(expected_code: &'static str) -> Self {
        Self {
            inner: SsoAccountService::new(),
            expected_code,
        }
    }
}

impl AccountService for ChallengeSsoService {
    async fn challenge(
        &self,
        principal: &AccountPrincipal,
        code: &str,
    ) -> Result<AccountPrincipal, AccountError> {
        if principal.subject == "alice-sso"
            && principal.security_stamp == "stamp-1"
            && code == self.expected_code
        {
            Ok(principal.clone())
        } else {
            Err(AccountError::InvalidCredentials)
        }
    }

    async fn is_session_valid(&self, viewer: &Viewer, stamp: &str) -> Result<bool, AccountError> {
        self.inner.is_session_valid(viewer, stamp).await
    }

    async fn allows(&self, panel: &str, viewer: &Viewer, path: &str) -> Result<bool, AccountError> {
        self.inner.allows(panel, viewer, path).await
    }

    async fn profile(&self, viewer: &Viewer) -> Result<AccountProfile, AccountError> {
        self.inner.profile(viewer).await
    }

    async fn update_profile(
        &self,
        viewer: &Viewer,
        display_name: &str,
    ) -> Result<(), AccountError> {
        self.inner.update_profile(viewer, display_name).await
    }

    async fn tenants(&self, viewer: &Viewer) -> Result<Vec<AccountTenant>, AccountError> {
        self.inner.tenants(viewer).await
    }

    async fn select_tenant(&self, viewer: &Viewer, tenant: &str) -> Result<(), AccountError> {
        self.inner.select_tenant(viewer, tenant).await
    }

    fn supports_password(&self) -> bool {
        false
    }
}

pub(super) struct WorkPage;

impl LiveComponent for WorkPage {
    fn render(&self, _: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_static("External-auth workbench");
    }
}
