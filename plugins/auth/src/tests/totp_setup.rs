use crate::{
    verify_recovery_code, AuthError, AuthPrincipal, SecondFactorAccounts, StoredTotp, TotpAccounts,
    TotpSecret, TotpSetup, TwoFactorLogin, RECOVERY_CODE_COUNT, SECOND_FACTOR_QUOTA,
    TOTP_STEP_SECONDS,
};
use kxed_core::crypto::{AppKey, Signer, MIN_APP_KEY_BYTES};
use kxed_core::{AppErr, GuardName, Identity, StatusCode};
use kxed_plugin_security::RateLimiter;
use std::sync::Mutex;
use std::time::UNIX_EPOCH;

#[derive(Default)]
struct Account {
    totp: Mutex<Option<(TotpSecret, Option<i64>)>>,
    recovery: Mutex<Vec<String>>,
}

impl SecondFactorAccounts for Account {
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
        stored.retain(|digest| !verify_recovery_code(code, digest));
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

fn signer() -> Signer {
    Signer::new(AppKey::from_bytes(&[1; MIN_APP_KEY_BYTES]).unwrap())
}

fn setup() -> TotpSetup {
    TotpSetup::new(
        signer(),
        &GuardName::new("user").unwrap(),
        RateLimiter::process_local(),
    )
}

fn user(subject: &str) -> Identity {
    Identity::new(GuardName::new("user").unwrap(), subject, "token").unwrap()
}

fn current_code(secret: &str) -> String {
    let secret = TotpSecret::from_base32(secret).unwrap();
    let now = kxed_core::clock::now().duration_since(UNIX_EPOCH).unwrap();
    secret.code(now.as_secs() as i64 / TOTP_STEP_SECONDS)
}

fn code_of<T>(result: Result<T, AppErr>) -> (StatusCode, Option<String>) {
    let Err(error) = result else {
        panic!("expected an error");
    };
    (error.status(), error.code().map(str::to_owned))
}

fn conflict(code: &str) -> (StatusCode, Option<String>) {
    (StatusCode::CONFLICT, Some(code.to_owned()))
}

#[tokio::test]
async fn enabling_takes_effect_only_after_the_first_code_and_burns_its_step() {
    let (accounts, totp, alice) = (Account::default(), setup(), user("7"));
    let enrollment = totp
        .begin(&accounts, &alice, "Acme", "alice")
        .await
        .unwrap();
    assert!(enrollment
        .uri
        .starts_with("otpauth://totp/Acme:alice?secret="));
    assert!(
        accounts.totp.lock().unwrap().is_none(),
        "nothing is stored before confirmation"
    );
    assert_eq!(
        code_of(
            totp.confirm(&accounts, &alice, &enrollment.setup, "abcdef")
                .await
        ),
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            Some("second_factor_invalid".to_owned())
        )
    );
    let code = current_code(&enrollment.secret);
    let codes = totp
        .confirm(&accounts, &alice, &enrollment.setup, &code)
        .await
        .unwrap();
    assert_eq!(codes.len(), RECOVERY_CODE_COUNT);
    assert_eq!(
        code_of(totp.begin(&accounts, &alice, "Acme", "alice").await),
        conflict("two_factor_enabled")
    );
    assert_eq!(
        code_of(
            totp.confirm(&accounts, &alice, &enrollment.setup, &code)
                .await
        ),
        conflict("two_factor_enabled")
    );

    let login = TwoFactorLogin::new(
        signer(),
        &GuardName::new("user").unwrap(),
        RateLimiter::process_local(),
    );
    let challenge = login.challenge(&AuthPrincipal::new("7")).unwrap();
    assert_eq!(
        login
            .open(&challenge)
            .unwrap()
            .verify(&accounts, &code)
            .await
            .unwrap_err()
            .code(),
        Some("second_factor_invalid"),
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
    let (accounts, totp) = (Account::default(), setup());
    let enrollment = totp
        .begin(&accounts, &user("7"), "Acme", "alice")
        .await
        .unwrap();
    let code = current_code(&enrollment.secret);
    let invalid = (
        StatusCode::UNPROCESSABLE_ENTITY,
        Some("totp_setup_invalid".to_owned()),
    );
    assert_eq!(
        code_of(
            totp.confirm(&accounts, &user("8"), &enrollment.setup, &code)
                .await
        ),
        invalid
    );
    assert_eq!(
        code_of(
            totp.confirm(
                &accounts,
                &user("7"),
                &format!("{}x", enrollment.setup),
                &code
            )
            .await
        ),
        invalid
    );
    let admin = Identity::new(GuardName::new("admin").unwrap(), "7", "token").unwrap();
    assert_eq!(
        code_of(
            totp.confirm(&accounts, &admin, &enrollment.setup, &code)
                .await
        )
        .0,
        StatusCode::UNAUTHORIZED
    );
    assert!(accounts.totp.lock().unwrap().is_none());
}

#[tokio::test]
async fn confirmation_failures_share_the_login_second_factor_count() {
    let accounts = Account::default();
    let limiter = RateLimiter::process_local();
    let guard = GuardName::new("user").unwrap();
    let totp = TotpSetup::new(signer(), &guard, limiter.clone());
    let login = TwoFactorLogin::new(signer(), &guard, limiter);
    let alice = user("7");
    let enrollment = totp
        .begin(&accounts, &alice, "Acme", "alice")
        .await
        .unwrap();
    let pending = login
        .open(&login.challenge(&AuthPrincipal::new("7")).unwrap())
        .unwrap();
    pending.verify(&accounts, "123456").await.unwrap_err();
    for _ in 1..SECOND_FACTOR_QUOTA.burst() {
        assert_eq!(
            code_of(
                totp.confirm(&accounts, &alice, &enrollment.setup, "000000x")
                    .await
            )
            .0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
    let code = current_code(&enrollment.secret);
    assert_eq!(
        code_of(
            totp.confirm(&accounts, &alice, &enrollment.setup, &code)
                .await
        ),
        (
            StatusCode::TOO_MANY_REQUESTS,
            Some("rate_limited".to_owned())
        )
    );
}

#[tokio::test]
async fn regenerating_replaces_every_recovery_code_and_disabling_clears_them() {
    let (accounts, totp, alice) = (Account::default(), setup(), user("7"));
    assert_eq!(
        code_of(totp.regenerate_recovery_codes(&accounts, &alice).await),
        conflict("two_factor_not_enabled")
    );
    let enrollment = totp
        .begin(&accounts, &alice, "Acme", "alice")
        .await
        .unwrap();
    let code = current_code(&enrollment.secret);
    let first = totp
        .confirm(&accounts, &alice, &enrollment.setup, &code)
        .await
        .unwrap();
    let second = totp
        .regenerate_recovery_codes(&accounts, &alice)
        .await
        .unwrap();
    assert_eq!(second.len(), RECOVERY_CODE_COUNT);
    assert!(
        !accounts
            .consume_recovery_code("7", &first[0])
            .await
            .unwrap(),
        "old codes are void"
    );
    assert!(accounts
        .consume_recovery_code("7", &second[0])
        .await
        .unwrap());

    totp.disable(&accounts, &alice).await.unwrap();
    assert!(accounts.totp("7").await.unwrap().is_none());
    assert!(!accounts
        .consume_recovery_code("7", &second[1])
        .await
        .unwrap());
    totp.begin(&accounts, &alice, "Acme", "alice")
        .await
        .unwrap();
}
