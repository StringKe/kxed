use kxed::plugins::livecell::{fly::account::*, Viewer};
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Default)]
pub(super) struct Directory(pub AtomicU64);

impl AccountService for Directory {
    fn login<'a>(
        &'a self,
        username: &'a str,
        password: &'a str,
        _source: Option<IpAddr>,
    ) -> AccountFuture<'a, AccountLogin> {
        Box::pin(async move {
            if username != "alice" || password != "test-password" {
                return Err(AccountError::InvalidCredentials);
            }
            Ok(AccountLogin::Authenticated(AccountPrincipal {
                subject: "1001".into(),
                security_stamp: self.0.load(Ordering::SeqCst).to_string(),
            }))
        })
    }

    fn session_valid<'a>(&'a self, viewer: &'a Viewer, stamp: &'a str) -> AccountFuture<'a, bool> {
        Box::pin(async move {
            Ok(viewer.subject() == Some("1001")
                && stamp == self.0.load(Ordering::SeqCst).to_string())
        })
    }

    fn allows<'a>(&'a self, _: &'a str, viewer: &'a Viewer, _: &'a str) -> AccountFuture<'a, bool> {
        Box::pin(async move { Ok(viewer.subject() == Some("1001")) })
    }

    fn profile<'a>(&'a self, _: &'a Viewer) -> AccountFuture<'a, AccountProfile> {
        Box::pin(async {
            Ok(AccountProfile {
                username: "alice".into(),
                display_name: "Alice".into(),
                totp_enabled: false,
            })
        })
    }

    fn tenants<'a>(&'a self, _: &'a Viewer) -> AccountFuture<'a, Vec<AccountTenant>> {
        Box::pin(async { Ok(vec![]) })
    }

    fn challenge<'a>(
        &'a self,
        _: &'a AccountChallenge,
        _: &'a str,
    ) -> AccountFuture<'a, AccountPrincipal> {
        Box::pin(async { Err(AccountError::Denied) })
    }

    fn update_profile<'a>(&'a self, _: &'a Viewer, _: &'a str) -> AccountFuture<'a, ()> {
        Box::pin(async { Err(AccountError::Denied) })
    }

    fn change_password<'a>(
        &'a self,
        _: &'a Viewer,
        _: &'a str,
        _: &'a str,
    ) -> AccountFuture<'a, ()> {
        Box::pin(async { Err(AccountError::Denied) })
    }

    fn select_tenant<'a>(&'a self, _: &'a Viewer, _: &'a str) -> AccountFuture<'a, ()> {
        Box::pin(async { Err(AccountError::Denied) })
    }

    fn begin_totp<'a>(&'a self, _: &'a Viewer, _: &'a str) -> AccountFuture<'a, TotpEnrollment> {
        Box::pin(async { Err(AccountError::Denied) })
    }

    fn confirm_totp<'a>(&'a self, _: &'a Viewer, _: &'a str) -> AccountFuture<'a, ()> {
        Box::pin(async { Err(AccountError::Denied) })
    }

    fn disable_totp<'a>(&'a self, _: &'a Viewer, _: &'a str, _: &'a str) -> AccountFuture<'a, ()> {
        Box::pin(async { Err(AccountError::Denied) })
    }
}
