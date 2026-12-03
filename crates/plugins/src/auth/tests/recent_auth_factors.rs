use super::recent_auth::{code_of, identity, required, WINDOW};
use crate::auth::{
    AppCtxAuth, AuthError, AuthPlugin, AuthSessionValidator, MemoryAuthStore, RecentAuth,
    StoredAuthSession, RECENT_AUTH_LIFETIME, RECENT_AUTH_QUOTA,
};
use crate::security::RateLimiter;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use kxed_core::crypto::{AppKey, Signer, MIN_APP_KEY_BYTES};
use kxed_core::plugin::PluginManager;
use kxed_core::{AppCtx, AppErr, ConfigLoader, ProcessTopology, SecretString, StatusCode};
use serde::Serialize;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

fn signer(byte: u8) -> Signer {
    Signer::new(AppKey::from_bytes(&[byte; MIN_APP_KEY_BYTES]).unwrap())
}

fn passwordless() -> RecentAuth {
    RecentAuth::without_password(signer(7), RateLimiter::process_local())
}

struct AlwaysValid;

impl AuthSessionValidator for AlwaysValid {
    async fn is_valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
        Ok(true)
    }
}

#[tokio::test]
async fn passwordless_issue_and_factor_allowlist_enforce_reauth_factors() {
    let auth = passwordless();
    let alice = identity("user", "42", "sess-1");

    let otp = auth.issue(&alice, "otp").unwrap();
    let oauth = auth.issue(&alice, "oauth").unwrap();
    let fund = auth.issue(&alice, "fund_password").unwrap();

    auth.check(&alice, Some(&otp), WINDOW).unwrap();
    auth.check(&alice, Some(&oauth), WINDOW).unwrap();
    auth.check(&alice, Some(&fund), WINDOW).unwrap();

    assert_eq!(
        auth.check_factor(&alice, Some(&otp), WINDOW, &[]).unwrap(),
        "otp"
    );
    assert_eq!(
        auth.check_factor(&alice, Some(&otp), WINDOW, &["otp", "fund_password"])
            .unwrap(),
        "otp"
    );
    assert_eq!(
        auth.check_factor(&alice, Some(&fund), WINDOW, &["fund_password"])
            .unwrap(),
        "fund_password"
    );
    assert_eq!(
        code_of(auth.check_factor(&alice, Some(&otp), WINDOW, &["fund_password"])),
        required()
    );
    assert_eq!(
        code_of(auth.check_factor(&alice, Some(&oauth), WINDOW, &["otp", "passkey"])),
        required()
    );
    assert_eq!(
        code_of(auth.check_factor(
            &identity("user", "42", "sess-2"),
            Some(&otp),
            WINDOW,
            &["otp"]
        )),
        required()
    );
    assert_eq!(
        code_of(auth.check_factor(&alice, Some(&otp), Duration::ZERO, &["otp"])),
        required()
    );
}

#[tokio::test]
async fn invalid_reauth_factors_and_missing_password_verifier_are_rejected() {
    let auth = passwordless();
    let alice = identity("user", "42", "sess-1");
    let invalid = (
        StatusCode::BAD_REQUEST,
        Some("auth_invalid_factor".to_owned()),
    );
    let long = "a".repeat(65);
    for bad in ["", "OTP", "sms:otp", "fund password", "a|b", long.as_str()] {
        assert_eq!(code_of(auth.issue(&alice, bad)), invalid, "{bad:?}");
        assert_eq!(
            code_of(auth.confirm_with(&alice, bad, || async { Ok(true) }).await),
            invalid,
            "{bad:?}"
        );
    }

    let missing = auth
        .confirm(&alice, SecretString::from("irrelevant"), "hash".to_owned())
        .await;
    assert_eq!(
        code_of(missing),
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Some("state_not_registered".to_owned())
        )
    );
}

#[tokio::test]
async fn confirm_with_rate_limits_per_factor_clears_on_success_and_propagates_custom_errors() {
    let auth = passwordless();
    let alice = identity("user", "42", "sess-1");
    let invalid = (
        StatusCode::UNPROCESSABLE_ENTITY,
        Some("invalid_reauth_proof".to_owned()),
    );

    for _ in 1..RECENT_AUTH_QUOTA.burst() {
        assert_eq!(
            code_of(
                auth.confirm_with(&alice, "otp", || async { Ok(false) })
                    .await
            ),
            invalid
        );
    }

    let token = auth
        .confirm_with(&alice, "otp", || async { Ok(true) })
        .await
        .unwrap();
    assert_eq!(
        auth.check_factor(&alice, Some(&token), WINDOW, &["otp"])
            .unwrap(),
        "otp"
    );

    for _ in 0..RECENT_AUTH_QUOTA.burst() {
        assert_eq!(
            code_of(
                auth.confirm_with(&alice, "otp", || async { Ok(false) })
                    .await
            ),
            invalid,
            "a successful confirmation cleared the previous otp failures"
        );
    }

    let called = Arc::new(AtomicUsize::new(0));
    let seen = called.clone();
    assert_eq!(
        code_of(
            auth.confirm_with(&alice, "otp", move || async move {
                seen.fetch_add(1, Ordering::SeqCst);
                Ok(true)
            })
            .await
        ),
        (
            StatusCode::TOO_MANY_REQUESTS,
            Some("rate_limited".to_owned())
        )
    );
    assert_eq!(
        called.load(Ordering::SeqCst),
        0,
        "a rate-limited attempt must not run the verification closure"
    );

    // 同一用户的不同重认证因子独立计数，互不阻塞。
    let fund = auth
        .confirm_with(&alice, "fund_password", || async { Ok(true) })
        .await
        .unwrap();
    assert_eq!(
        auth.check_factor(&alice, Some(&fund), WINDOW, &["fund_password"])
            .unwrap(),
        "fund_password"
    );

    let custom = auth
        .confirm_with(&alice, "oauth", || async {
            Err(AppErr::conflict("upstream reauth session expired").with_code("reauth_expired"))
        })
        .await;
    assert_eq!(
        code_of(custom),
        (StatusCode::CONFLICT, Some("reauth_expired".to_owned()))
    );
}

#[test]
fn legacy_confirmation_payload_without_factor_defaults_to_password() {
    #[derive(Serialize)]
    enum LegacyCredential {
        Session(String),
    }

    #[derive(Serialize)]
    struct LegacyConfirmation {
        guard: String,
        subject: String,
        credential: LegacyCredential,
        confirmed_at: u64,
    }

    let signer = signer(9);
    let now = kxed_core::clock::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let legacy = LegacyConfirmation {
        guard: "user".to_owned(),
        subject: "42".to_owned(),
        credential: LegacyCredential::Session("sess-1".to_owned()),
        confirmed_at: now,
    };
    let token = signer
        .sign_token("auth password confirmation", &legacy, RECENT_AUTH_LIFETIME)
        .unwrap();
    let auth = RecentAuth::without_password(signer, RateLimiter::process_local());
    let alice = identity("user", "42", "sess-1");

    assert_eq!(
        auth.check_factor(&alice, Some(&token), WINDOW, &["password"])
            .unwrap(),
        "password"
    );
    assert_eq!(
        code_of(auth.check_factor(&alice, Some(&token), WINDOW, &["otp"])),
        required()
    );
}

#[tokio::test]
async fn passwordless_auth_plugin_boots_without_password_config_and_serves_core_primitives() {
    let config = ConfigLoader::testing()
        .with_override(
            "app.key",
            STANDARD.encode(std::array::from_fn::<u8, MIN_APP_KEY_BYTES, _>(|i| {
                3u8.wrapping_add((i as u8).wrapping_mul(37)) ^ (i as u8)
            })),
        )
        .unwrap()
        .load()
        .unwrap();
    let mut manager = PluginManager::new();
    manager.provide_framework_state(config).unwrap();
    manager
        .provide_framework_state(ProcessTopology::single_process())
        .unwrap();
    manager
        .register(AuthPlugin::new().with_store(MemoryAuthStore::new(8).unwrap(), AlwaysValid))
        .unwrap();
    manager.boot().await.unwrap();

    let ctx = AppCtx::new(manager.app_state());
    let sessions = ctx.auth_sessions().unwrap();
    let two_factor = ctx.two_factor_login().unwrap();
    let recent = ctx.recent_auth().unwrap();
    let rate = ctx.auth_rate_limiter().unwrap();

    let principal = crate::auth::AuthPrincipal::new("42");
    let issued = sessions
        .issue_token(principal.clone(), crate::auth::LoginOptions::default())
        .await
        .unwrap();
    assert!(!issued.session.id.is_empty());

    let challenge = two_factor.challenge(&principal).unwrap();
    assert_eq!(two_factor.open(&challenge).unwrap().subject(), "42");

    let alice = identity("user", "42", &issued.session.id);
    let token = recent
        .confirm_with(&alice, "otp", || async { Ok(true) })
        .await
        .unwrap();
    assert_eq!(
        recent
            .check_factor(&alice, Some(&token), WINDOW, &["otp"])
            .unwrap(),
        "otp"
    );

    rate.check_attempt("phone_otp", "+8613800138000", None)
        .await
        .unwrap();
    rate.clear_identifier("phone_otp", "+8613800138000", None)
        .await;

    manager.shutdown().await.unwrap();
}
