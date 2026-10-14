use crate::{
    hash_recovery_code, recovery_codes, verify_recovery_code, AuthError, AuthPrincipal,
    SecondFactorAccounts, StoredTotp, TotpSecret, TwoFactorLogin, TOTP_STEP_SECONDS,
};
use kxed_core::crypto::{AppKey, Signer, MIN_APP_KEY_BYTES};
use kxed_core::{AppErr, GuardName, StatusCode};
use std::sync::Mutex;
use std::time::UNIX_EPOCH;

struct Account {
    secret: Option<TotpSecret>,
    last_step: Mutex<Option<i64>>,
    recovery: Mutex<Vec<String>>,
}

impl SecondFactorAccounts for Account {
    async fn totp(&self, subject: &str) -> Result<Option<StoredTotp>, AuthError> {
        assert_eq!(subject, "7");
        Ok(self.secret.clone().map(|secret| StoredTotp {
            secret,
            last_step: *self.last_step.lock().unwrap(),
        }))
    }

    async fn advance_totp(&self, _subject: &str, step: i64) -> Result<bool, AuthError> {
        let mut last = self.last_step.lock().unwrap();
        if last.is_some_and(|last| last >= step) {
            return Ok(false);
        }
        *last = Some(step);
        Ok(true)
    }

    async fn consume_recovery_code(&self, _subject: &str, code: &str) -> Result<bool, AuthError> {
        let mut stored = self.recovery.lock().unwrap();
        let before = stored.len();
        stored.retain(|digest| !verify_recovery_code(code, digest));
        Ok(stored.len() < before)
    }
}

fn login(key: u8, guard: &str) -> TwoFactorLogin {
    let key = AppKey::from_bytes(&[key; MIN_APP_KEY_BYTES]).unwrap();
    TwoFactorLogin::new(Signer::new(key), &GuardName::new(guard).unwrap())
}

fn account(secret: Option<TotpSecret>, recovery: &[String]) -> Account {
    Account {
        secret,
        last_step: Mutex::new(None),
        recovery: Mutex::new(
            recovery
                .iter()
                .map(|code| hash_recovery_code(code).unwrap().unwrap())
                .collect(),
        ),
    }
}

fn current_code(secret: &TotpSecret) -> String {
    let now = kxed_core::clock::now().duration_since(UNIX_EPOCH).unwrap();
    secret.code(now.as_secs() as i64 / TOTP_STEP_SECONDS)
}

fn code_of(result: Result<(), AppErr>) -> (StatusCode, Option<String>) {
    let error = result.unwrap_err();
    (error.status(), error.code().map(str::to_owned))
}

fn invalid_factor() -> (StatusCode, Option<String>) {
    (
        StatusCode::UNAUTHORIZED,
        Some("second_factor_invalid".to_owned()),
    )
}

#[test]
fn a_challenge_opens_only_for_the_guard_and_key_that_signed_it() {
    let user = login(1, "user");
    let principal = AuthPrincipal::new("7")
        .with_tenant("acme")
        .with_security_stamp("stamp");
    let challenge = user.challenge(&principal).unwrap();
    let pending = user.open(&challenge).unwrap();
    assert_eq!((pending.subject(), pending.tenant()), ("7", Some("acme")));
    let issued = pending.into_principal();
    assert_eq!(issued.security_stamp, None);
    for (opener, token) in [
        (login(1, "admin"), challenge.clone()),
        (login(2, "user"), challenge.clone()),
        (login(1, "user"), format!("{challenge}x")),
    ] {
        let error = opener.open(&token).unwrap_err();
        assert_eq!(error.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(error.code(), Some("login_challenge_invalid"));
    }
}

#[tokio::test]
async fn a_totp_code_passes_once_and_its_replay_is_rejected() {
    let secret = TotpSecret::generate().unwrap();
    let accounts = account(Some(secret.clone()), &[]);
    let user = login(1, "user");
    let pending = user
        .open(&user.challenge(&AuthPrincipal::new("7")).unwrap())
        .unwrap();
    let code = current_code(&secret);
    let (first, racing) = tokio::join!(
        pending.verify(&accounts, &code),
        pending.verify(&accounts, &code)
    );
    assert!(
        first.is_ok() != racing.is_ok(),
        "exactly one concurrent submission of a code wins"
    );
    assert_eq!(
        code_of(pending.verify(&accounts, &code).await),
        invalid_factor()
    );
    assert_eq!(
        code_of(pending.verify(&accounts, "000000x").await),
        invalid_factor()
    );
}

#[tokio::test]
async fn a_recovery_code_is_consumed_and_an_account_without_totp_rejects_codes() {
    let codes = recovery_codes(2).unwrap();
    let accounts = account(None, &codes);
    let user = login(1, "user");
    let pending = user
        .open(&user.challenge(&AuthPrincipal::new("7")).unwrap())
        .unwrap();
    pending.verify(&accounts, &codes[0]).await.unwrap();
    assert_eq!(
        code_of(pending.verify(&accounts, &codes[0]).await),
        invalid_factor()
    );
    assert_eq!(
        code_of(pending.verify(&accounts, "123456").await),
        invalid_factor()
    );
    pending
        .verify(&accounts, &codes[1].to_uppercase())
        .await
        .unwrap();
}
