use kxed_livecell::Viewer;
use kxed_livecell::fly::account::*;
use std::net::IpAddr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

pub(super) struct Directory {
    state: Mutex<State>,
    session_checks: AtomicUsize,
    allows_in_flight: AtomicUsize,
    allows_peak: AtomicUsize,
}

struct State {
    password: String,
    must_change_password: bool,
    stamp: u64,
    totp: bool,
    enrollment: bool,
    recovery: bool,
    challenge_failures: u32,
    tenant: bool,
    /// 第二个成员租户 gamma；关掉它就是只属于一个租户的账户。
    second_tenant: bool,
    display_name: String,
    last_source: Option<IpAddr>,
    revoke_on_accept: bool,
    deny_challenge: bool,
    limit_logins: bool,
}

pub(super) const CHALLENGE_FAILURES: u32 = 5;

impl Default for Directory {
    fn default() -> Self {
        Self {
            state: Mutex::new(State {
                password: "correct-password".to_string(),
                must_change_password: false,
                stamp: 1,
                totp: false,
                enrollment: false,
                recovery: true,
                challenge_failures: 0,
                tenant: true,
                second_tenant: true,
                display_name: "Alice".to_string(),
                last_source: None,
                revoke_on_accept: false,
                deny_challenge: false,
                limit_logins: false,
            }),
            session_checks: AtomicUsize::new(0),
            allows_in_flight: AtomicUsize::new(0),
            allows_peak: AtomicUsize::new(0),
        }
    }
}

impl Directory {
    /// 换安全戳，与改密、停用或删除账户一样让已签发的会话与挑战失效。
    pub fn revoke(&self) {
        self.state.lock().unwrap().stamp += 1;
    }
    /// 下一次接受密码或挑战码之后立刻换安全戳：账户在 service 放行与签发认证记录之间被停用的竞态。
    pub fn revoke_after_next_acceptance(&self) {
        self.state.lock().unwrap().revoke_on_accept = true;
    }
    /// 下一次 `challenge` 返回 `Denied`：service 核对时才发现安全戳已换。
    pub fn deny_next_challenge(&self) {
        self.state.lock().unwrap().deny_challenge = true;
    }
    /// 之后的密码登录一律 `RateLimited`：这个来源的额度已满。
    pub fn limit_logins(&self) {
        self.state.lock().unwrap().limit_logins = true;
    }
    pub fn revoke_tenant(&self) {
        self.state.lock().unwrap().tenant = false;
    }
    pub fn leave_second_tenant(&self) {
        self.state.lock().unwrap().second_tenant = false;
    }
    pub fn require_totp(&self) {
        self.state.lock().unwrap().totp = true;
    }
    pub fn require_password_change(&self) {
        self.state.lock().unwrap().must_change_password = true;
    }
    pub fn current_password(&self) -> String {
        self.state.lock().unwrap().password.clone()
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

    fn accepted(state: &mut State) -> AccountPrincipal {
        let principal = Self::principal(state);
        if std::mem::take(&mut state.revoke_on_accept) {
            state.stamp += 1;
        }
        principal
    }

    fn member(state: &State, tenant: &str) -> bool {
        (tenant == "alpha" && state.tenant) || (tenant == "gamma" && state.second_tenant)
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
    async fn login(
        &self,
        username: &str,
        password: &str,
        source: Option<IpAddr>,
    ) -> Result<AccountLogin, AccountError> {
        let mut state = self.state.lock().unwrap();
        state.last_source = source;
        if state.limit_logins {
            return Err(AccountError::RateLimited);
        }
        if username != "alice" || password != state.password {
            return Err(AccountError::InvalidCredentials);
        }
        let principal = Self::accepted(&mut state);
        Ok(if state.totp {
            AccountLogin::Challenge(principal)
        } else {
            AccountLogin::Authenticated(principal)
        })
    }

    async fn challenge(
        &self,
        principal: &AccountPrincipal,
        code: &str,
    ) -> Result<AccountPrincipal, AccountError> {
        let mut state = self.state.lock().unwrap();
        if std::mem::take(&mut state.deny_challenge) {
            return Err(AccountError::Denied);
        }
        if state.challenge_failures >= CHALLENGE_FAILURES {
            return Err(AccountError::RateLimited);
        }
        if *principal != Self::principal(&state) || code != "recovery-code" || !state.recovery {
            state.challenge_failures += 1;
            return Err(AccountError::InvalidCredentials);
        }
        state.recovery = false;
        state.challenge_failures = 0;
        Ok(Self::accepted(&mut state))
    }

    async fn is_session_valid(&self, viewer: &Viewer, stamp: &str) -> Result<bool, AccountError> {
        self.session_checks.fetch_add(1, Ordering::SeqCst);
        let state = self.state.lock().unwrap();
        Ok(viewer.subject() == Some("alice")
            && stamp == state.stamp.to_string()
            && viewer
                .tenant()
                .is_none_or(|tenant| Self::member(&state, tenant)))
    }

    async fn allows(&self, _: &str, viewer: &Viewer, _: &str) -> Result<bool, AccountError> {
        let now = self.allows_in_flight.fetch_add(1, Ordering::SeqCst) + 1;
        self.allows_peak.fetch_max(now, Ordering::SeqCst);
        tokio::task::yield_now().await;
        self.allows_in_flight.fetch_sub(1, Ordering::SeqCst);
        Ok(Self::known(viewer).is_ok())
    }

    async fn profile(&self, viewer: &Viewer) -> Result<AccountProfile, AccountError> {
        Self::known(viewer)?;
        let state = self.state.lock().unwrap();
        Ok(AccountProfile::with_identifier(
            "alice",
            state.display_name.clone(),
            state.totp,
        ))
    }

    async fn compliance_state(&self, viewer: &Viewer) -> Result<AccountCompliance, AccountError> {
        Self::known(viewer)?;
        let state = self.state.lock().unwrap();
        Ok(AccountCompliance {
            must_change_password: state.must_change_password,
            totp_enabled: state.totp,
        })
    }

    async fn update_profile(&self, viewer: &Viewer, name: &str) -> Result<(), AccountError> {
        Self::known(viewer)?;
        self.state.lock().unwrap().display_name = name.to_string();
        Ok(())
    }

    async fn change_password(
        &self,
        viewer: &Viewer,
        current: &str,
        password: &str,
    ) -> Result<(), AccountError> {
        Self::known(viewer)?;
        if password.chars().count() < MIN_PASSWORD_CHARS {
            return Err(AccountError::PasswordRejected);
        }
        let mut state = self.state.lock().unwrap();
        if current != state.password {
            return Err(AccountError::InvalidCredentials);
        }
        state.password = password.to_string();
        state.must_change_password = false;
        state.stamp += 1;
        Ok(())
    }

    async fn complete_forced_password_change(
        &self,
        viewer: &Viewer,
        password: &str,
    ) -> Result<(), AccountError> {
        Self::known(viewer)?;
        if password.chars().count() < MIN_PASSWORD_CHARS {
            return Err(AccountError::PasswordRejected);
        }
        let mut state = self.state.lock().unwrap();
        if !state.must_change_password {
            return Err(AccountError::Denied);
        }
        state.password = password.to_string();
        state.must_change_password = false;
        state.stamp += 1;
        Ok(())
    }

    async fn tenants(&self, viewer: &Viewer) -> Result<Vec<AccountTenant>, AccountError> {
        Self::known(viewer)?;
        let state = self.state.lock().unwrap();
        Ok([("alpha", "Alpha team"), ("gamma", "Gamma team")]
            .into_iter()
            .filter(|(id, _)| Self::member(&state, id))
            .map(|(id, name)| AccountTenant {
                id: id.to_string(),
                name: name.to_string(),
            })
            .collect())
    }

    async fn select_tenant(&self, viewer: &Viewer, tenant: &str) -> Result<(), AccountError> {
        Self::known(viewer)?;
        if Self::member(&self.state.lock().unwrap(), tenant) {
            Ok(())
        } else {
            Err(AccountError::NotMember)
        }
    }

    async fn begin_totp(
        &self,
        viewer: &Viewer,
        password: &str,
    ) -> Result<PendingTotp, AccountError> {
        Self::known(viewer)?;
        let mut state = self.state.lock().unwrap();
        if password != state.password {
            return Err(AccountError::InvalidCredentials);
        }
        state.enrollment = true;
        Ok(PendingTotp {
            secret: "test-secret".into(),
            uri: "otpauth://totp/test?secret=test-secret".into(),
            recovery_codes: vec!["recovery-code".into()],
        })
    }

    async fn begin_forced_totp(&self, viewer: &Viewer) -> Result<PendingTotp, AccountError> {
        Self::known(viewer)?;
        let mut state = self.state.lock().unwrap();
        if state.totp {
            return Err(AccountError::Conflict);
        }
        state.enrollment = true;
        Ok(PendingTotp {
            secret: "test-secret".into(),
            uri: "otpauth://totp/test?secret=test-secret".into(),
            recovery_codes: vec!["recovery-code".into()],
        })
    }

    async fn confirm_totp(&self, viewer: &Viewer, code: &str) -> Result<(), AccountError> {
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
    }

    async fn disable_totp(
        &self,
        viewer: &Viewer,
        password: &str,
        code: &str,
    ) -> Result<(), AccountError> {
        Self::known(viewer)?;
        let mut state = self.state.lock().unwrap();
        if password != state.password || code != "123456" {
            return Err(AccountError::InvalidCredentials);
        }
        state.totp = false;
        state.stamp += 1;
        Ok(())
    }

    async fn regenerate_recovery_codes(
        &self,
        viewer: &Viewer,
        code: &str,
    ) -> Result<Vec<String>, AccountError> {
        Self::known(viewer)?;
        let state = self.state.lock().unwrap();
        if !state.totp {
            return Err(AccountError::Conflict);
        }
        if code != "123456" {
            return Err(AccountError::InvalidCredentials);
        }
        Ok(vec!["regen-code-1".into(), "regen-code-2".into()])
    }

    async fn current_principal(
        &self,
        viewer: &Viewer,
    ) -> Result<Option<AccountPrincipal>, AccountError> {
        Self::known(viewer)?;
        let state = self.state.lock().unwrap();
        Ok(Some(Self::principal(&state)))
    }
}
