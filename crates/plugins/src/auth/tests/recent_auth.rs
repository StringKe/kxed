use crate::auth::{
    AppCtxAuth, AuthPlugin, PasswordVerifier, RecentAuth, PASSWORD_CONFIRMATION_QUOTA,
};
use crate::security::RateLimiter;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use kxed_core::crypto::{AppKey, Signer, MIN_APP_KEY_BYTES};
use kxed_core::plugin::PluginManager;
use kxed_core::{
    AppCtx, AppErr, CallFailure, ConfigLoader, FailureClass, GuardName, Identity, SecretString,
    StatusCode,
};
use std::time::{Duration, UNIX_EPOCH};

pub(super) const WINDOW: Duration = Duration::from_secs(900);
const PASSWORD: &str = "correct horse";

/// 最低的哈希成本让每个用例的几次 Argon2 运算在 debug 构建下也很快。
pub(super) async fn boot() -> (PluginManager, String) {
    let config = ConfigLoader::testing()
        .with_override(
            "app.key",
            STANDARD.encode(std::array::from_fn::<u8, MIN_APP_KEY_BYTES, _>(|i| {
                1u8.wrapping_add((i as u8).wrapping_mul(37)) ^ (i as u8)
            })),
        )
        .unwrap()
        .with_override("auth.password.hash_memory_kib", 8)
        .unwrap()
        .with_override("auth.password.hash_iterations", 1)
        .unwrap()
        .load()
        .unwrap();
    let mut manager = PluginManager::new();
    manager.provide_framework_state(config).unwrap();
    manager.register(AuthPlugin::new()).unwrap();
    manager.boot().await.unwrap();
    let stored = passwords(&manager).hash(password()).await.unwrap();
    (manager, stored)
}

fn passwords(manager: &PluginManager) -> std::sync::Arc<PasswordVerifier> {
    manager.app_state().require::<PasswordVerifier>().unwrap()
}

pub(super) fn recent_auth(manager: &PluginManager) -> RecentAuth {
    AppCtx::new(manager.app_state()).recent_auth().unwrap()
}

pub(super) fn password() -> SecretString {
    SecretString::from(PASSWORD)
}

pub(super) fn identity(guard: &str, subject: &str, session: &str) -> Identity {
    Identity::new(GuardName::new(guard).unwrap(), subject, "token")
        .unwrap()
        .with_auth_session(session)
        .unwrap()
}

fn jwt(expires: u64) -> Identity {
    Identity::new(GuardName::new("user").unwrap(), "7", "jwt")
        .unwrap()
        .with_expires_at(UNIX_EPOCH + Duration::from_secs(expires))
}

pub(super) fn code_of<T>(result: Result<T, AppErr>) -> (StatusCode, Option<String>) {
    let Err(error) = result else {
        panic!("expected an error");
    };
    (error.status(), error.code().map(str::to_owned))
}

pub(super) fn required() -> (StatusCode, Option<String>) {
    (
        StatusCode::FORBIDDEN,
        Some("auth_password_confirmation_required".to_owned()),
    )
}

#[tokio::test]
async fn a_confirmation_admits_only_its_own_login_within_the_window() {
    let (mut manager, stored) = boot().await;
    let auth = recent_auth(&manager);
    let alice = identity("user", "7", "s1");
    let token = auth.confirm(&alice, password(), stored).await.unwrap();
    auth.check(&alice, Some(&token), WINDOW).unwrap();
    for other in [
        identity("user", "8", "s1"),
        identity("user", "7", "s2"),
        identity("admin", "7", "s1"),
    ] {
        assert_eq!(
            code_of(auth.check(&other, Some(&token), WINDOW)),
            required(),
            "{other:?}"
        );
    }
    assert_eq!(code_of(auth.check(&alice, None, WINDOW)), required());
    assert_eq!(
        code_of(auth.check(&alice, Some(&format!("{token}x")), WINDOW)),
        required()
    );
    let foreign = RecentAuth::new(
        Signer::new(AppKey::from_bytes(&[2; MIN_APP_KEY_BYTES]).unwrap()),
        RateLimiter::process_local(),
        passwords(&manager),
    );
    assert_eq!(
        code_of(foreign.check(&alice, Some(&token), WINDOW)),
        required(),
        "another app.key does not accept it"
    );
    assert_eq!(
        code_of(auth.check(&alice, Some(&token), Duration::ZERO)),
        required(),
        "a confirmation older than max_age is stale"
    );
    manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_jwt_confirmation_is_bound_to_that_jwt_and_an_unbound_identity_is_refused() {
    let (mut manager, stored) = boot().await;
    let auth = recent_auth(&manager);
    let first = jwt(4_000_000_000);
    let token = auth
        .confirm(&first, password(), stored.clone())
        .await
        .unwrap();
    auth.check(&first, Some(&token), WINDOW).unwrap();
    assert_eq!(
        code_of(auth.check(&jwt(4_000_000_060), Some(&token), WINDOW)),
        required(),
        "another JWT of the same account cannot use it"
    );
    let bare = Identity::new(GuardName::new("user").unwrap(), "7", "jwt").unwrap();
    let unsupported = auth.confirm(&bare, password(), stored).await.unwrap_err();
    assert_eq!(unsupported.class(), FailureClass::Settled);
    assert!(!unsupported.may_have_executed());
    assert_eq!(
        code_of::<()>(Err(unsupported)),
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Some("auth_password_confirmation_unsupported".to_owned())
        )
    );
    assert_eq!(code_of(auth.check(&bare, Some(&token), WINDOW)), required());
    manager.shutdown().await.unwrap();
}

/// 同一秒签发、TTL 相同的两张 JWT 到期时刻相同，带 `jti` 时仍各自需要确认。
#[tokio::test]
async fn a_jwt_with_a_jti_is_bound_to_its_jti_rather_than_its_expiry() {
    let (mut manager, stored) = boot().await;
    let auth = recent_auth(&manager);
    let with_id = |jti: &str| jwt(4_000_000_000).with_credential_id(jti).unwrap();
    let phone = with_id("phone");
    let token = auth.confirm(&phone, password(), stored).await.unwrap();
    auth.check(&phone, Some(&token), WINDOW).unwrap();
    for other in [with_id("laptop"), jwt(4_000_000_000)] {
        assert_eq!(
            code_of(auth.check(&other, Some(&token), WINDOW)),
            required(),
            "{other:?}"
        );
    }
    let session = identity("user", "7", "phone");
    assert_eq!(
        code_of(auth.check(&session, Some(&token), WINDOW)),
        required(),
        "a jti never matches an authentication record with the same text"
    );
    manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn wrong_passwords_count_per_account_and_a_confirmation_clears_them() {
    let (mut manager, stored) = boot().await;
    let auth = recent_auth(&manager);
    let alice = identity("user", "7", "s1");
    let wrong = || SecretString::from("wrong horse");
    let invalid = (
        StatusCode::UNPROCESSABLE_ENTITY,
        Some("invalid_password".to_owned()),
    );
    for _ in 1..PASSWORD_CONFIRMATION_QUOTA.burst() {
        assert_eq!(
            code_of(auth.confirm(&alice, wrong(), stored.clone()).await),
            invalid
        );
    }
    auth.confirm(&alice, password(), stored.clone())
        .await
        .unwrap();
    for _ in 0..PASSWORD_CONFIRMATION_QUOTA.burst() {
        assert_eq!(
            code_of(auth.confirm(&alice, wrong(), stored.clone()).await),
            invalid,
            "a confirmation cleared the earlier failures"
        );
    }
    assert_eq!(
        code_of(auth.confirm(&alice, password(), stored.clone()).await),
        (
            StatusCode::TOO_MANY_REQUESTS,
            Some("rate_limited".to_owned())
        ),
        "the right password is refused too once the account is out of attempts"
    );
    auth.confirm(&identity("user", "8", "s2"), password(), stored)
        .await
        .unwrap();
    manager.shutdown().await.unwrap();
}
