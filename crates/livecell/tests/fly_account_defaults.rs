#![cfg(feature = "fly")]

use kxed_livecell::fly::account::{
    AccountError, AccountPrincipal, AccountProfile, AccountService, AccountTenant,
    SharedAccountService,
};
use kxed_livecell::Viewer;
use std::sync::{Arc, Mutex};

/// 零密码自定义账户服务：完全不实现 `login`、`challenge`、`change_password`、`begin_totp`、`confirm_totp`、`disable_totp`。
struct PasswordlessService {
    display_name: Mutex<String>,
}

impl PasswordlessService {
    fn new(display_name: &str) -> Self {
        Self {
            display_name: Mutex::new(display_name.to_owned()),
        }
    }
}

impl AccountService for PasswordlessService {
    async fn is_session_valid(&self, viewer: &Viewer, stamp: &str) -> Result<bool, AccountError> {
        Ok(viewer.subject() == Some("u-1") && stamp == "stamp-1")
    }

    async fn allows(&self, _: &str, viewer: &Viewer, _: &str) -> Result<bool, AccountError> {
        Ok(viewer.subject() == Some("u-1"))
    }

    async fn profile(&self, viewer: &Viewer) -> Result<AccountProfile, AccountError> {
        if viewer.subject() != Some("u-1") {
            return Err(AccountError::Denied);
        }
        Ok(AccountProfile::with_identifier(
            "+8613800138000",
            self.display_name.lock().unwrap().clone(),
            false,
        ))
    }

    async fn update_profile(&self, viewer: &Viewer, name: &str) -> Result<(), AccountError> {
        if viewer.subject() != Some("u-1") {
            return Err(AccountError::Denied);
        }
        *self.display_name.lock().unwrap() = name.to_owned();
        Ok(())
    }

    async fn tenants(&self, _: &Viewer) -> Result<Vec<AccountTenant>, AccountError> {
        Ok(vec![AccountTenant {
            id: "alpha".to_owned(),
            name: "Alpha".to_owned(),
        }])
    }

    async fn select_tenant(&self, _: &Viewer, tenant: &str) -> Result<(), AccountError> {
        if tenant == "alpha" {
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
        if viewer.subject() != Some("u-1") {
            return Err(AccountError::Denied);
        }
        match factor {
            "otp" if proof == "123456" => Ok(()),
            "otp" => Err(AccountError::InvalidCredentials),
            _ => Err(AccountError::Denied),
        }
    }
}

/// 传统密码服务：只覆写 `confirm_password`，验证 `supports_password` 与 `confirm_reauth` 的默认委托语义。
struct LegacyPasswordService;

impl AccountService for LegacyPasswordService {
    async fn is_session_valid(&self, _: &Viewer, _: &str) -> Result<bool, AccountError> {
        Ok(true)
    }

    async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, AccountError> {
        Ok(true)
    }

    async fn profile(&self, _: &Viewer) -> Result<AccountProfile, AccountError> {
        Ok(AccountProfile::with_identifier("alice", "Alice", false))
    }

    async fn update_profile(&self, _: &Viewer, _: &str) -> Result<(), AccountError> {
        Ok(())
    }

    async fn tenants(&self, _: &Viewer) -> Result<Vec<AccountTenant>, AccountError> {
        Ok(Vec::new())
    }

    async fn select_tenant(&self, _: &Viewer, _: &str) -> Result<(), AccountError> {
        Err(AccountError::NotMember)
    }

    async fn confirm_password(&self, _: &Viewer, password: &str) -> Result<(), AccountError> {
        if password == "secret-pass" {
            Ok(())
        } else {
            Err(AccountError::InvalidCredentials)
        }
    }
}

#[test]
fn profile_with_identifier_keeps_username_compatible() {
    let profile = AccountProfile::with_identifier("alice@example.com", "Alice", true);
    assert_eq!(profile.identifier(), "alice@example.com");
    assert_eq!(profile.username, "alice@example.com");
    assert_eq!(profile.display_name, "Alice");
    assert!(profile.totp_enabled);
}

#[tokio::test]
async fn passwordless_service_inherits_denied_defaults_across_arc_and_shared() {
    let service = Arc::new(PasswordlessService::new("Ada"));
    let shared = SharedAccountService::new(service.clone());
    let viewer = Viewer::authenticated("u-1");
    let principal = AccountPrincipal {
        subject: "u-1".to_owned(),
        security_stamp: "stamp-1".to_owned(),
    };

    assert!(!service.supports_password());
    assert!(!shared.supports_password());
    assert_eq!(
        shared.login("u-1", "pw", None).await,
        Err(AccountError::Denied)
    );
    assert_eq!(
        shared.challenge(&principal, "000000").await,
        Err(AccountError::Denied)
    );
    assert_eq!(
        shared.change_password(&viewer, "old", "new").await,
        Err(AccountError::Denied)
    );
    assert!(matches!(
        shared.begin_totp(&viewer, "pw").await,
        Err(AccountError::Denied)
    ));
    assert_eq!(
        shared.confirm_totp(&viewer, "123456").await,
        Err(AccountError::Denied)
    );
    assert_eq!(
        shared.disable_totp(&viewer, "pw", "123456").await,
        Err(AccountError::Denied)
    );

    assert_eq!(
        shared.confirm_reauth(&viewer, "otp", "123456").await,
        Ok(())
    );
    assert_eq!(
        shared.confirm_reauth(&viewer, "otp", "000000").await,
        Err(AccountError::InvalidCredentials)
    );
    assert_eq!(
        shared.confirm_reauth(&viewer, "password", "123456").await,
        Err(AccountError::Denied)
    );
}

#[tokio::test]
async fn confirm_reauth_delegates_password_factor_to_confirm_password_by_default() {
    let shared = SharedAccountService::new(LegacyPasswordService);
    let viewer = Viewer::authenticated("alice");

    assert!(shared.supports_password());
    assert_eq!(
        shared
            .confirm_reauth(&viewer, "password", "secret-pass")
            .await,
        Ok(())
    );
    assert_eq!(
        shared.confirm_reauth(&viewer, "password", "wrong").await,
        Err(AccountError::InvalidCredentials)
    );
    assert_eq!(
        shared.confirm_reauth(&viewer, "otp", "123456").await,
        Err(AccountError::Denied)
    );
}
