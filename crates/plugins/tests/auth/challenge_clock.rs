//! `TestClock` 是进程级的：前移时钟的用例单独成一个测试二进制，`cargo test` 下不改动同进程其他用例读到的时间。

use kxed_core::crypto::{AppKey, Signer, MIN_APP_KEY_BYTES};
use kxed_core::testing::TestClock;
use kxed_core::StatusCode;
use kxed_plugins::auth::{AuthPrincipal, TwoFactorLogin, LOGIN_CHALLENGE_LIFETIME};
use kxed_plugins::security::RateLimiter;
use std::time::Duration;

#[test]
fn a_challenge_expires_after_its_lifetime() {
    let clock = TestClock::new();
    clock.freeze();
    let key = AppKey::from_bytes(&[1; MIN_APP_KEY_BYTES]).unwrap();
    let user = TwoFactorLogin::new(Signer::new(key), "user", RateLimiter::process_local()).unwrap();
    let challenge = user.challenge(&AuthPrincipal::new("7")).unwrap();
    clock.travel(LOGIN_CHALLENGE_LIFETIME - Duration::from_secs(1));
    user.open(&challenge).unwrap();
    clock.travel(Duration::from_secs(2));
    let error = user.open(&challenge).unwrap_err();
    assert_eq!(
        (error.status(), error.code()),
        (StatusCode::UNAUTHORIZED, Some("invalid_login_challenge"))
    );
}
