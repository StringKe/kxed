use kxed::plugins::livecell::{fly::account::*, Viewer};
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Default)]
pub(super) struct Directory(pub AtomicU64);

impl AccountService for Directory {
    async fn login(
        &self,
        username: &str,
        password: &str,
        _source: Option<IpAddr>,
    ) -> Result<AccountLogin, AccountError> {
        if username != "alice" || password != "test-password" {
            return Err(AccountError::InvalidCredentials);
        }
        Ok(AccountLogin::Authenticated(AccountPrincipal {
            subject: "1001".into(),
            security_stamp: self.0.load(Ordering::SeqCst).to_string(),
        }))
    }

    async fn is_session_valid(&self, viewer: &Viewer, stamp: &str) -> Result<bool, AccountError> {
        Ok(viewer.subject() == Some("1001") && stamp == self.0.load(Ordering::SeqCst).to_string())
    }

    async fn allows(&self, _: &str, viewer: &Viewer, _: &str) -> Result<bool, AccountError> {
        Ok(viewer.subject() == Some("1001"))
    }

    async fn profile(&self, _: &Viewer) -> Result<AccountProfile, AccountError> {
        Ok(AccountProfile {
            username: "alice".into(),
            display_name: "Alice".into(),
            totp_enabled: false,
        })
    }

    async fn tenants(&self, _: &Viewer) -> Result<Vec<AccountTenant>, AccountError> {
        Ok(vec![])
    }

    async fn challenge(
        &self,
        _: &AccountPrincipal,
        _: &str,
    ) -> Result<AccountPrincipal, AccountError> {
        Err(AccountError::Denied)
    }

    async fn update_profile(&self, _: &Viewer, _: &str) -> Result<(), AccountError> {
        Err(AccountError::Denied)
    }

    async fn change_password(&self, _: &Viewer, _: &str, _: &str) -> Result<(), AccountError> {
        Err(AccountError::Denied)
    }

    async fn select_tenant(&self, _: &Viewer, _: &str) -> Result<(), AccountError> {
        Err(AccountError::Denied)
    }

    async fn begin_totp(&self, _: &Viewer, _: &str) -> Result<PendingTotp, AccountError> {
        Err(AccountError::Denied)
    }

    async fn confirm_totp(&self, _: &Viewer, _: &str) -> Result<(), AccountError> {
        Err(AccountError::Denied)
    }

    async fn disable_totp(&self, _: &Viewer, _: &str, _: &str) -> Result<(), AccountError> {
        Err(AccountError::Denied)
    }
}
