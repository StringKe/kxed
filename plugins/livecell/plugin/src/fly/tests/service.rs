use kxed_livecell::Viewer;
use kxed_livecell_fly::account::*;
use std::net::IpAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

pub(super) struct Directory {
    state: Mutex<State>,
    session_checks: AtomicUsize,
    allows_in_flight: AtomicUsize,
    allows_peak: AtomicUsize,
}

struct State {
    password: String,
    stamp: u64,
    totp: bool,
    enrollment: bool,
    recovery: bool,
    challenge_failures: u32,
    tenant: bool,
    display_name: String,
    last_source: Option<IpAddr>,
}

pub(super) const CHALLENGE_FAILURES: u32 = 5;

impl Default for Directory {
    fn default() -> Self {
        Self {
            state: Mutex::new(State {
                password: "correct-password".to_string(),
                stamp: 1,
                totp: false,
                enrollment: false,
                recovery: true,
                challenge_failures: 0,
                tenant: true,
                display_name: "Alice".to_string(),
                last_source: None,
            }),
            session_checks: AtomicUsize::new(0),
            allows_in_flight: AtomicUsize::new(0),
            allows_peak: AtomicUsize::new(0),
        }
    }
}

impl Directory {
    pub fn revoke(&self) {
        self.state.lock().unwrap().stamp += 1;
    }
    pub fn revoke_tenant(&self) {
        self.state.lock().unwrap().tenant = false;
    }
    pub fn require_totp(&self) {
        self.state.lock().unwrap().totp = true;
    }
    pub fn session_checks(&self) -> usize {
        self.session_checks.load(Ordering::SeqCst)
    }
    pub fn allows_peak(&self) -> usize {
        self.allows_peak.load(Ordering::SeqCst)
    }
    /// 最近一次登录收到的来源地址。
    pub fn last_source(&self) -> Option<IpAddr> {
        self.state.lock().unwrap().last_source
    }

    fn principal(state: &State) -> AccountPrincipal {
        AccountPrincipal {
            subject: "alice".to_string(),
            security_stamp: state.stamp.to_string(),
        }
    }

    fn known(viewer: &Viewer) -> Result<(), AccountError> {
        if viewer.subject() == Some("alice") {
            Ok(())
        } else {
            Err(AccountError::Denied)
        }
    }
}

impl AccountService for Directory {
    fn login<'a>(
        &'a self,
        username: &'a str,
        password: &'a str,
        source: Option<IpAddr>,
    ) -> AccountFuture<'a, AccountLogin> {
        Box::pin(async move {
            let mut state = self.state.lock().unwrap();
            state.last_source = source;
            if username != "alice" || password != state.password {
                return Err(AccountError::InvalidCredentials);
            }
            let principal = Self::principal(&state);
            Ok(if state.totp {
                AccountLogin::Challenge(AccountChallenge { principal })
            } else {
                AccountLogin::Authenticated(principal)
            })
        })
    }

    fn challenge<'a>(
        &'a self,
        challenge: &'a AccountChallenge,
        code: &'a str,
    ) -> AccountFuture<'a, AccountPrincipal> {
        Box::pin(async move {
            let mut state = self.state.lock().unwrap();
            if state.challenge_failures >= CHALLENGE_FAILURES {
                return Err(AccountError::RateLimited);
            }
            if challenge.principal != Self::principal(&state)
                || code != "recovery-code"
                || !state.recovery
            {
                state.challenge_failures += 1;
                return Err(AccountError::InvalidCredentials);
            }
            state.recovery = false;
            state.challenge_failures = 0;
            Ok(Self::principal(&state))
        })
    }

    fn session_valid<'a>(&'a self, viewer: &'a Viewer, stamp: &'a str) -> AccountFuture<'a, bool> {
        self.session_checks.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move {
            let state = self.state.lock().unwrap();
            Ok(viewer.subject() == Some("alice")
                && stamp == state.stamp.to_string()
                && (viewer.tenant().is_none() || viewer.tenant() == Some("alpha") && state.tenant))
        })
    }

    fn allows<'a>(&'a self, _: &'a str, viewer: &'a Viewer, _: &'a str) -> AccountFuture<'a, bool> {
        Box::pin(async move {
            let now = self.allows_in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            self.allows_peak.fetch_max(now, Ordering::SeqCst);
            tokio::task::yield_now().await;
            self.allows_in_flight.fetch_sub(1, Ordering::SeqCst);
            Ok(Self::known(viewer).is_ok())
        })
    }

    fn profile<'a>(&'a self, viewer: &'a Viewer) -> AccountFuture<'a, AccountProfile> {
        Box::pin(async move {
            Self::known(viewer)?;
            let state = self.state.lock().unwrap();
            Ok(AccountProfile {
                username: "alice".to_string(),
                display_name: state.display_name.clone(),
                totp_enabled: state.totp,
            })
        })
    }

    fn update_profile<'a>(&'a self, viewer: &'a Viewer, name: &'a str) -> AccountFuture<'a, ()> {
        Box::pin(async move {
            Self::known(viewer)?;
            self.state.lock().unwrap().display_name = name.to_string();
            Ok(())
        })
    }

    fn change_password<'a>(
        &'a self,
        viewer: &'a Viewer,
        current: &'a str,
        password: &'a str,
    ) -> AccountFuture<'a, ()> {
        Box::pin(async move {
            Self::known(viewer)?;
            let mut state = self.state.lock().unwrap();
            if current != state.password {
                return Err(AccountError::InvalidCredentials);
            }
            state.password = password.to_string();
            state.stamp += 1;
            Ok(())
        })
    }

    fn tenants<'a>(&'a self, viewer: &'a Viewer) -> AccountFuture<'a, Vec<AccountTenant>> {
        Box::pin(async move {
            Self::known(viewer)?;
            Ok(if self.state.lock().unwrap().tenant {
                vec![AccountTenant {
                    id: "alpha".to_string(),
                    name: "Alpha team".to_string(),
                }]
            } else {
                vec![]
            })
        })
    }

    fn select_tenant<'a>(&'a self, viewer: &'a Viewer, tenant: &'a str) -> AccountFuture<'a, ()> {
        Box::pin(async move {
            Self::known(viewer)?;
            if tenant == "alpha" && self.state.lock().unwrap().tenant {
                Ok(())
            } else {
                Err(AccountError::Denied)
            }
        })
    }

    fn begin_totp<'a>(
        &'a self,
        viewer: &'a Viewer,
        password: &'a str,
    ) -> AccountFuture<'a, TotpEnrollment> {
        Box::pin(async move {
            Self::known(viewer)?;
            let mut state = self.state.lock().unwrap();
            if password != state.password {
                return Err(AccountError::InvalidCredentials);
            }
            state.enrollment = true;
            Ok(TotpEnrollment {
                secret: "test-secret".into(),
                uri: "otpauth://totp/test?secret=test-secret".into(),
                recovery_codes: vec!["recovery-code".into()],
            })
        })
    }

    fn confirm_totp<'a>(&'a self, viewer: &'a Viewer, code: &'a str) -> AccountFuture<'a, ()> {
        Box::pin(async move {
            Self::known(viewer)?;
            let mut state = self.state.lock().unwrap();
            if !state.enrollment || code != "123456" {
                return Err(AccountError::InvalidCredentials);
            }
            state.enrollment = false;
            state.totp = true;
            state.recovery = true;
            state.stamp += 1;
            Ok(())
        })
    }

    fn disable_totp<'a>(
        &'a self,
        viewer: &'a Viewer,
        password: &'a str,
        code: &'a str,
    ) -> AccountFuture<'a, ()> {
        Box::pin(async move {
            Self::known(viewer)?;
            let mut state = self.state.lock().unwrap();
            if password != state.password || code != "123456" {
                return Err(AccountError::InvalidCredentials);
            }
            state.totp = false;
            state.stamp += 1;
            Ok(())
        })
    }
}
