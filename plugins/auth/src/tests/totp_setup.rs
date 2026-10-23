use super::stateful::accepting;
use crate::{
    matches_recovery_code, AppCtxAuth, AuthError, AuthGuard, AuthPlugin, AuthPrincipal,
    MemoryAuthStore, StoredTotp, TotpAccounts, TotpSecret, TotpSetup, TwoFactorAccounts,
    TwoFactorLogin, RECOVERY_CODE_COUNT, TOTP_STEP_SECONDS, TWO_FACTOR_QUOTA,
};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use kxed_core::crypto::{AppKey, Signer, MIN_APP_KEY_BYTES};
use kxed_core::testing::PluginHarness;
use kxed_core::{AppErr, GuardName, Identity, StatusCode};
use kxed_plugin_security::RateLimiter;
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

type Enrolled = Option<(TotpSecret, Option<i64>)>;

/// 克隆共享同一份状态：`TotpSetup` 持有一份，用例从另一份读写入结果。
#[derive(Clone, Default)]
struct Account {
    totp: Arc<Mutex<Enrolled>>,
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

fn signer() -> Signer {
    Signer::new(AppKey::from_bytes(&[1; MIN_APP_KEY_BYTES]).unwrap())
}

fn setup(accounts: &Account) -> TotpSetup<Account> {
    TotpSetup::new(
        signer(),
        "user",
        RateLimiter::process_local(),
        accounts.clone(),
    )
    .unwrap()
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
    let accounts = Account::default();
    let (totp, alice) = (setup(&accounts), user("7"));
    let enrollment = totp.begin(&alice, "Acme", "alice").await.unwrap();
    assert!(enrollment
        .uri
        .starts_with("otpauth://totp/Acme:alice?secret="));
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

/// 生成的恢复码摘要不出来时是 500 `Settled`：重试生成的码格式相同，结论不变。
#[test]
fn a_malformed_generated_recovery_code_is_a_settled_invariant() {
    use kxed_core::{CallFailure, FailureClass};
    assert!(crate::totp_setup::generated_hash(&crate::recovery_codes(1).unwrap()[0]).is_ok());
    let error = crate::totp_setup::generated_hash("not-a-recovery-code").unwrap_err();
    assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(error.class(), FailureClass::Settled);
}

#[tokio::test]
async fn regenerating_replaces_every_recovery_code_and_disabling_clears_them() {
    let accounts = Account::default();
    let (totp, alice) = (setup(&accounts), user("7"));
    assert_eq!(
        code_of(totp.regenerate_recovery_codes(&alice).await),
        conflict("totp_disabled_conflict")
    );
    let enrollment = totp.begin(&alice, "Acme", "alice").await.unwrap();
    let code = current_code(&enrollment.secret);
    let first = totp
        .confirm(&alice, &enrollment.setup, &code)
        .await
        .unwrap();
    let second = totp.regenerate_recovery_codes(&alice).await.unwrap();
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

    totp.disable(&alice).await.unwrap();
    assert!(accounts.totp("7").await.unwrap().is_none());
    assert!(!accounts
        .consume_recovery_code("7", &second[1])
        .await
        .unwrap());
    totp.begin(&alice, "Acme", "alice").await.unwrap();
}

/// 非缺省 guard 经 ctx 取两步登录与 TOTP 管理：只认这个 guard 的身份，它签出的 challenge 缺省 guard 的入口打不开；
/// 缺登记的 guard 与 `auth_sessions_of` 同一个 500。
#[tokio::test]
async fn ctx_entries_of_a_named_guard_work_for_that_guard_only() {
    let store = || MemoryAuthStore::new(16).unwrap();
    let admin = AuthGuard::new("admin")
        .unwrap()
        .with_store(store(), accepting());
    let plugin = AuthPlugin::new()
        .with_store(store(), accepting())
        .guard(admin);
    let mut running = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("app.key", STANDARD.encode([1; MIN_APP_KEY_BYTES]))
        .plugin(plugin)
        .boot()
        .await
        .unwrap();
    let ctx = running.app().clone();
    let accounts = Account::default();
    let totp = ctx.totp_setup_of("admin", accounts.clone()).unwrap();
    assert_eq!(
        code_of(totp.begin(&user("7"), "Acme", "alice").await).0,
        StatusCode::UNAUTHORIZED
    );
    let staff = Identity::new(GuardName::new("admin").unwrap(), "7", "token").unwrap();
    let enrollment = totp.begin(&staff, "Acme", "alice").await.unwrap();
    let code = current_code(&enrollment.secret);
    let codes = totp
        .confirm(&staff, &enrollment.setup, &code)
        .await
        .unwrap();

    let admin_login = ctx.two_factor_login_of("admin").unwrap();
    let challenge = admin_login.challenge(&AuthPrincipal::new("7")).unwrap();
    let default_login = ctx.two_factor_login().unwrap();
    assert_eq!(
        code_of(default_login.open(&challenge)).1.as_deref(),
        Some("invalid_login_challenge")
    );
    let pending = admin_login.open(&challenge).unwrap();
    pending.verify(&accounts, &codes[0]).await.unwrap();
    for error in [
        ctx.two_factor_login_of("missing").map(drop).unwrap_err(),
        ctx.totp_setup_of("missing", accounts.clone())
            .map(drop)
            .unwrap_err(),
    ] {
        assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(error.code(), Some("auth_store_not_registered"));
    }
    running.shutdown().await.unwrap();
}
