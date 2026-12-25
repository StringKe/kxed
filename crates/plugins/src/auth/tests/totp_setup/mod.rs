mod recovery;

use crate::auth::{
    AuthError, AuthPrincipal, RECOVERY_CODE_COUNT, StoredTotp, TOTP_STEP_SECONDS, TWO_FACTOR_QUOTA,
    TotpAccounts, TotpSecret, TotpSetup, TwoFactorAccounts, TwoFactorLogin, matches_recovery_code,
};
use crate::security::RateLimiter;
use kxed_core::crypto::{AppKey, MIN_APP_KEY_BYTES, Signer};
use kxed_core::{AppErr, GuardName, Identity, StatusCode};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

type Enrolled = Option<(TotpSecret, Option<i64>)>;

/// 克隆句柄共享同一份内存状态，供 `TotpSetup` 与断言两侧读写。
#[derive(Clone, Default)]
pub(super) struct Account {
    pub(super) totp: Arc<Mutex<Enrolled>>,
    recovery: Arc<Mutex<Vec<String>>>,
}

impl TwoFactorAccounts for Account {
    async fn security_stamp(&self, _subject: &str) -> Result<Option<String>, AuthError> {
        Ok(None)
    }

    async fn totp(&self, subject: &str) -> Result<Option<StoredTotp>, AuthError> {
        assert_eq!(subject, "7");
        Ok(self
            .totp
            .lock()
            .unwrap()
            .clone()
            .map(|(secret, last_step)| StoredTotp { secret, last_step }))
    }

    async fn advance_totp(&self, _subject: &str, step: i64) -> Result<bool, AuthError> {
        let mut totp = self.totp.lock().unwrap();
        match totp.as_mut() {
            Some((_, last)) if last.is_none_or(|last| last < step) => {
                *last = Some(step);
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    async fn consume_recovery_code(&self, _subject: &str, code: &str) -> Result<bool, AuthError> {
        let mut stored = self.recovery.lock().unwrap();
        let before = stored.len();
        stored.retain(|digest| !matches_recovery_code(code, digest));
        Ok(stored.len() < before)
    }
}

impl TotpAccounts for Account {
    async fn enable_totp(
        &self,
        subject: &str,
        secret: &TotpSecret,
        step: i64,
        recovery_hashes: Vec<String>,
    ) -> Result<bool, AuthError> {
        assert_eq!(subject, "7");
        let mut totp = self.totp.lock().unwrap();
        if totp.is_some() {
            return Ok(false);
        }
        *totp = Some((secret.clone(), Some(step)));
        *self.recovery.lock().unwrap() = recovery_hashes;
        Ok(true)
    }

    async fn disable_totp(&self, _subject: &str) -> Result<(), AuthError> {
        *self.totp.lock().unwrap() = None;
        self.recovery.lock().unwrap().clear();
        Ok(())
    }

    async fn replace_recovery_codes(
        &self,
        _subject: &str,
        recovery_hashes: Vec<String>,
    ) -> Result<bool, AuthError> {
        if self.totp.lock().unwrap().is_none() {
            return Ok(false);
        }
        *self.recovery.lock().unwrap() = recovery_hashes;
        Ok(true)
    }
}

pub(super) fn signer() -> Signer {
    Signer::new(AppKey::from_bytes(&[1; MIN_APP_KEY_BYTES]).unwrap())
}

pub(super) fn setup(accounts: &Account) -> TotpSetup<Account> {
    TotpSetup::new(
        signer(),
        "user",
        RateLimiter::process_local(),
        accounts.clone(),
    )
    .unwrap()
}

pub(super) fn user(subject: &str) -> Identity {
    Identity::new(GuardName::new("user").unwrap(), subject, "token").unwrap()
}

pub(super) fn current_code(secret: &str) -> String {
    let secret = TotpSecret::from_base32(secret).unwrap();
    let now = kxed_core::clock::now().duration_since(UNIX_EPOCH).unwrap();
    secret.code(now.as_secs() as i64 / TOTP_STEP_SECONDS)
}

pub(super) fn code_of<T>(result: Result<T, AppErr>) -> (StatusCode, Option<String>) {
    let Err(error) = result else {
        panic!("expected an error");
    };
    (error.status(), error.code().map(str::to_owned))
}

pub(super) fn conflict(code: &str) -> (StatusCode, Option<String>) {
    (StatusCode::CONFLICT, Some(code.to_owned()))
}

#[tokio::test]
async fn enabling_takes_effect_only_after_the_first_code_and_burns_its_step() {
    let accounts = Account::default();
    let (totp, alice) = (setup(&accounts), user("7"));
    let enrollment = totp.begin(&alice, "Acme", "alice").await.unwrap();
    assert!(
        enrollment
            .uri
            .starts_with("otpauth://totp/Acme:alice?secret=")
    );
    assert!(
        accounts.totp.lock().unwrap().is_none(),
        "nothing is stored before confirmation"
    );
    assert_eq!(
        code_of(totp.confirm(&alice, &enrollment.setup, "abcdef").await),
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            Some("totp_invalid_code".to_owned())
        )
    );
    let code = current_code(&enrollment.secret);
    let codes = totp
        .confirm(&alice, &enrollment.setup, &code)
        .await
        .unwrap();
    assert_eq!(codes.len(), RECOVERY_CODE_COUNT);
    assert_eq!(
        code_of(totp.begin(&alice, "Acme", "alice").await),
        conflict("totp_enabled_conflict")
    );
    assert_eq!(
        code_of(totp.confirm(&alice, &enrollment.setup, &code).await),
        conflict("totp_enabled_conflict")
    );

    let login = TwoFactorLogin::new(signer(), "user", RateLimiter::process_local()).unwrap();
    let challenge = login.challenge(&AuthPrincipal::new("7")).unwrap();
    assert_eq!(
        login
            .open(&challenge)
            .unwrap()
            .verify(&accounts, &code)
            .await
            .unwrap_err()
            .code(),
        Some("invalid_two_factor"),
        "the confirming code cannot be replayed at login"
    );
    login
        .open(&challenge)
        .unwrap()
        .verify(&accounts, &codes[0])
        .await
        .unwrap();
}

#[tokio::test]
async fn a_setup_token_belongs_to_one_account_and_guard() {
    let accounts = Account::default();
    let totp = setup(&accounts);
    let enrollment = totp.begin(&user("7"), "Acme", "alice").await.unwrap();
    let code = current_code(&enrollment.secret);
    let invalid = (
        StatusCode::UNPROCESSABLE_ENTITY,
        Some("totp_invalid_setup".to_owned()),
    );
    assert_eq!(
        code_of(totp.confirm(&user("8"), &enrollment.setup, &code).await),
        invalid
    );
    assert_eq!(
        code_of(
            totp.confirm(&user("7"), &format!("{}x", enrollment.setup), &code)
                .await
        ),
        invalid
    );
    let admin = Identity::new(GuardName::new("admin").unwrap(), "7", "token").unwrap();
    assert_eq!(
        code_of(totp.confirm(&admin, &enrollment.setup, &code).await).0,
        StatusCode::UNAUTHORIZED
    );
    assert!(accounts.totp.lock().unwrap().is_none());
}

#[tokio::test]
async fn confirmation_failures_share_the_login_two_factor_count() {
    let accounts = Account::default();
    let limiter = RateLimiter::process_local();
    let guard = GuardName::new("user").unwrap();
    let totp = TotpSetup::new(signer(), &guard, limiter.clone(), accounts.clone()).unwrap();
    let login = TwoFactorLogin::new(signer(), &guard, limiter).unwrap();
    let alice = user("7");
    let enrollment = totp.begin(&alice, "Acme", "alice").await.unwrap();
    let pending = login
        .open(&login.challenge(&AuthPrincipal::new("7")).unwrap())
        .unwrap();
    pending.verify(&accounts, "123456").await.unwrap_err();
    for _ in 1..TWO_FACTOR_QUOTA.burst() {
        assert_eq!(
            code_of(totp.confirm(&alice, &enrollment.setup, "000000x").await).0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
    let code = current_code(&enrollment.secret);
    assert_eq!(
        code_of(totp.confirm(&alice, &enrollment.setup, &code).await),
        (
            StatusCode::TOO_MANY_REQUESTS,
            Some("rate_limited".to_owned())
        )
    );
}
