use crate::{
    hash_recovery_code, matches_recovery_code, recovery_codes, AuthError, AuthPrincipal,
    StoredTotp, TotpSecret, TwoFactorAccounts, TwoFactorLogin, LOGIN_CHALLENGE_LIFETIME,
    TOTP_STEP_SECONDS, TWO_FACTOR_QUOTA,
};
use kxed_core::crypto::{AppKey, Signer, MIN_APP_KEY_BYTES};
use kxed_core::testing::TestClock;
use kxed_core::{AppErr, StatusCode};
use kxed_plugin_security::RateLimiter;
use std::sync::Mutex;
use std::time::{Duration, UNIX_EPOCH};

struct Account {
    stamp: Mutex<Option<String>>,
    secret: Option<TotpSecret>,
    last_step: Mutex<Option<i64>>,
    recovery: Mutex<Vec<String>>,
}

impl TwoFactorAccounts for Account {
    async fn security_stamp(&self, subject: &str) -> Result<Option<String>, AuthError> {
        assert_eq!(subject, "7");
        Ok(self.stamp.lock().unwrap().clone())
    }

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
        stored.retain(|digest| !matches_recovery_code(code, digest));
        Ok(stored.len() < before)
    }
}

fn login(key: u8, guard: &str) -> TwoFactorLogin {
    let key = AppKey::from_bytes(&[key; MIN_APP_KEY_BYTES]).unwrap();
    TwoFactorLogin::new(Signer::new(key), guard, RateLimiter::process_local()).unwrap()
}

fn account(secret: Option<TotpSecret>, recovery: &[String]) -> Account {
    Account {
        stamp: Mutex::new(None),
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

/// 客户端每次提交都带回同一个 challenge，handler 每次 `open` 一份新的待验证登录。
async fn submit(
    user: &TwoFactorLogin,
    challenge: &str,
    accounts: &Account,
    code: &str,
) -> Result<AuthPrincipal, AppErr> {
    user.open(challenge).unwrap().verify(accounts, code).await
}

fn code_of(result: Result<AuthPrincipal, AppErr>) -> (StatusCode, Option<String>) {
    let error = result.unwrap_err();
    (error.status(), error.code().map(str::to_owned))
}

fn invalid_factor() -> (StatusCode, Option<String>) {
    (
        StatusCode::UNAUTHORIZED,
        Some("invalid_two_factor".to_owned()),
    )
}

fn invalid_challenge() -> (StatusCode, Option<String>) {
    (
        StatusCode::UNAUTHORIZED,
        Some("invalid_login_challenge".to_owned()),
    )
}

#[tokio::test]
async fn a_challenge_opens_only_for_the_guard_and_key_that_signed_it() {
    let user = login(1, "user");
    let principal = AuthPrincipal::new("7")
        .with_tenant("acme")
        .with_security_stamp("stamp");
    let challenge = user.challenge(&principal).unwrap();
    let pending = user.open(&challenge).unwrap();
    assert_eq!((pending.subject(), pending.tenant()), ("7", Some("acme")));
    let codes = recovery_codes(1).unwrap();
    let accounts = account(None, &codes);
    *accounts.stamp.lock().unwrap() = Some("stamp".to_owned());
    let issued = pending.verify(&accounts, &codes[0]).await.unwrap();
    assert_eq!(
        (issued.subject.as_str(), issued.tenant.as_deref()),
        ("7", Some("acme"))
    );
    assert_eq!(issued.security_stamp.as_deref(), Some("stamp"));
    for (opener, token) in [
        (login(1, "admin"), challenge.clone()),
        (login(2, "user"), challenge.clone()),
        (login(1, "user"), format!("{challenge}x")),
    ] {
        let error = opener.open(&token).unwrap_err();
        assert_eq!(error.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(error.code(), Some("invalid_login_challenge"));
    }
}

/// 拼错的 guard 名在构造时就报出，与 `AuthGuard::new` 同一规则；`?` 直接转成 `PluginError` 或 `AppErr`。
#[test]
fn a_misspelled_guard_is_rejected_when_the_entry_is_built() {
    let key = AppKey::from_bytes(&[1; MIN_APP_KEY_BYTES]).unwrap();
    for guard in ["Admin", "system", ""] {
        let built = TwoFactorLogin::new(
            Signer::new(key.clone()),
            guard,
            RateLimiter::process_local(),
        );
        let error = built.err().expect(guard);
        let plugin = kxed_core::plugin::PluginError::from(error);
        assert!(plugin.to_string().contains("guard name"), "{plugin}");
        assert_eq!(
            AppErr::from(error).status(),
            StatusCode::INTERNAL_SERVER_ERROR
        );
    }
}

#[test]
fn a_challenge_expires_after_its_lifetime() {
    let clock = TestClock::new();
    clock.freeze();
    let user = login(1, "user");
    let challenge = user.challenge(&AuthPrincipal::new("7")).unwrap();
    clock.travel(LOGIN_CHALLENGE_LIFETIME - Duration::from_secs(1));
    user.open(&challenge).unwrap();
    clock.travel(Duration::from_secs(2));
    let error = user.open(&challenge).unwrap_err();
    assert_eq!(
        (error.status(), error.code().map(str::to_owned)),
        invalid_challenge()
    );
}

#[tokio::test]
async fn a_changed_security_stamp_voids_the_challenge_without_consuming_the_code() {
    let codes = recovery_codes(1).unwrap();
    let accounts = account(None, &codes);
    *accounts.stamp.lock().unwrap() = Some("before".to_owned());
    let user = login(1, "user");
    let principal = AuthPrincipal::new("7").with_security_stamp("before");
    let challenge = user.challenge(&principal).unwrap();
    *accounts.stamp.lock().unwrap() = Some("after".to_owned());
    assert_eq!(
        code_of(submit(&user, &challenge, &accounts, &codes[0]).await),
        invalid_challenge()
    );
    let unstamped = user.challenge(&AuthPrincipal::new("7")).unwrap();
    assert_eq!(
        code_of(submit(&user, &unstamped, &accounts, &codes[0]).await),
        invalid_challenge()
    );
    *accounts.stamp.lock().unwrap() = Some("before".to_owned());
    let issued = submit(&user, &challenge, &accounts, &codes[0])
        .await
        .unwrap();
    assert_eq!(issued.security_stamp.as_deref(), Some("before"));
}

#[tokio::test]
async fn two_factor_failures_are_counted_per_account_and_cleared_on_success() {
    let secret = TotpSecret::generate().unwrap();
    let accounts = account(Some(secret.clone()), &[]);
    let user = login(1, "user");
    let challenge = user.challenge(&AuthPrincipal::new("7")).unwrap();
    for _ in 0..TWO_FACTOR_QUOTA.burst() - 1 {
        assert_eq!(
            code_of(submit(&user, &challenge, &accounts, "not-a-code").await),
            invalid_factor()
        );
    }
    submit(&user, &challenge, &accounts, &current_code(&secret))
        .await
        .unwrap();
    for _ in 0..TWO_FACTOR_QUOTA.burst() {
        assert_eq!(
            code_of(submit(&user, &challenge, &accounts, "not-a-code").await),
            invalid_factor(),
            "a success clears the earlier failures"
        );
    }
    let fresh = user.challenge(&AuthPrincipal::new("7")).unwrap();
    let saturated = crate::AuthMetrics::two_factor_limit_saturation_total();
    let limited = code_of(submit(&user, &fresh, &accounts, "not-a-code").await);
    assert!(
        crate::AuthMetrics::two_factor_limit_saturation_total() > saturated,
        "a full two-factor quota is counted under limit=\"two_factor\""
    );
    assert_eq!(
        limited,
        (
            StatusCode::TOO_MANY_REQUESTS,
            Some("rate_limited".to_owned())
        ),
        "a new challenge does not reset the account's count"
    );
}

#[tokio::test]
async fn a_totp_code_passes_once_and_its_replay_is_rejected() {
    let secret = TotpSecret::generate().unwrap();
    let accounts = account(Some(secret.clone()), &[]);
    let user = login(1, "user");
    let challenge = user.challenge(&AuthPrincipal::new("7")).unwrap();
    let code = current_code(&secret);
    let (first, racing) = tokio::join!(
        submit(&user, &challenge, &accounts, &code),
        submit(&user, &challenge, &accounts, &code)
    );
    assert!(
        first.is_ok() != racing.is_ok(),
        "exactly one concurrent submission of a code wins"
    );
    assert_eq!(
        code_of(submit(&user, &challenge, &accounts, &code).await),
        invalid_factor()
    );
    assert_eq!(
        code_of(submit(&user, &challenge, &accounts, "000000x").await),
        invalid_factor()
    );
}

#[tokio::test]
async fn a_recovery_code_is_consumed_and_an_account_without_totp_rejects_codes() {
    let codes = recovery_codes(2).unwrap();
    let accounts = account(None, &codes);
    let user = login(1, "user");
    let challenge = user.challenge(&AuthPrincipal::new("7")).unwrap();
    submit(&user, &challenge, &accounts, &codes[0])
        .await
        .unwrap();
    assert_eq!(
        code_of(submit(&user, &challenge, &accounts, &codes[0]).await),
        invalid_factor()
    );
    assert_eq!(
        code_of(submit(&user, &challenge, &accounts, "123456").await),
        invalid_factor()
    );
    submit(&user, &challenge, &accounts, &codes[1].to_uppercase())
        .await
        .unwrap();
}
