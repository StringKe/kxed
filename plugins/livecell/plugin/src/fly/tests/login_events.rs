//! Fly 账户页与 JSON 两步登录的失败发 auth 认证事件：密码或验证码不符是 `LoginFailed`，限流是 `LoginRateLimited`，
//! 与 `with_accounts()` 账户表同一口径；密码一步不透露账户是否存在，subject 为空，第二步带签名里的 subject。

use super::service::CHALLENGE_FAILURES;
use super::support::Fixture;
use axum::http::StatusCode;
use kxed_core::testing::EVENT_LIMIT;
use kxed_core::AppErr;
use kxed_plugin_auth::{AuthEvent, AuthObserver};
use tokio::sync::mpsc;

struct Recorder(mpsc::UnboundedSender<AuthEvent>);

impl AuthObserver for Recorder {
    async fn observe(&self, event: &AuthEvent) -> Result<(), AppErr> {
        let _ = self.0.send(event.clone());
        Ok(())
    }
}

type Events = mpsc::UnboundedReceiver<AuthEvent>;

async fn observed() -> (Fixture, Events) {
    let (sender, events) = mpsc::unbounded_channel();
    (Fixture::observed(Recorder(sender)).await, events)
}

/// 下一个事件的动作名与 subject。
async fn next(events: &mut Events) -> (&'static str, Option<String>) {
    let event = tokio::time::timeout(EVENT_LIMIT, events.recv())
        .await
        .expect("an auth event within EVENT_LIMIT")
        .expect("the observer queue stays open");
    (event.action(), event.subject().map(str::to_owned))
}

#[tokio::test]
async fn wrong_passwords_and_limited_sign_ins_on_the_login_page_are_auth_events() {
    let (mut fixture, mut events) = observed().await;
    let page = fixture.browser.get("/account/login").await;
    let credentials = [("username", "alice"), ("password", "not-the-password")];
    let refused = fixture
        .browser
        .post("/account/login", &page.csrf(), &credentials)
        .await;
    assert_eq!(refused.status, StatusCode::UNAUTHORIZED, "{}", refused.html);
    assert_eq!(next(&mut events).await, ("login_failed", None));

    fixture.directory.limit_logins();
    let limited = fixture.browser.login().await;
    assert_eq!(
        limited.status,
        StatusCode::TOO_MANY_REQUESTS,
        "{}",
        limited.html
    );
    assert_eq!(next(&mut events).await, ("login_rate_limited", None));
    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn wrong_codes_and_the_limit_on_the_challenge_page_are_auth_events() {
    let (mut fixture, mut events) = observed().await;
    fixture.directory.require_totp();
    fixture.browser.login().await;
    let page = fixture.browser.get("/account/challenge").await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.html);
    let alice = Some("alice".to_owned());
    for _ in 0..CHALLENGE_FAILURES {
        let wrong = fixture
            .browser
            .post("/account/challenge", &page.csrf(), &[("code", "000000")])
            .await;
        assert_eq!(wrong.status, StatusCode::UNAUTHORIZED, "{}", wrong.html);
        assert_eq!(next(&mut events).await, ("login_failed", alice.clone()));
    }
    let limited = fixture
        .browser
        .post("/account/challenge", &page.csrf(), &[("code", "000000")])
        .await;
    assert_eq!(
        limited.status,
        StatusCode::TOO_MANY_REQUESTS,
        "{}",
        limited.html
    );
    assert_eq!(next(&mut events).await, ("login_rate_limited", alice));
    fixture.running.shutdown().await.unwrap();
}

#[cfg(feature = "fly-seaorm")]
#[tokio::test]
async fn json_two_factor_failures_are_auth_events() {
    use crate::AppCtxLivecell;
    use kxed_core::SecretString;
    use kxed_plugin_auth::LoginStep;
    let (mut fixture, mut events) = observed().await;
    let factors = fixture.running.app().fly_two_factor().unwrap();
    let wrong = SecretString::from("not-the-password");
    factors.login("alice", wrong, None).await.unwrap_err();
    assert_eq!(next(&mut events).await, ("login_failed", None));

    fixture.directory.require_totp();
    let right = SecretString::from("correct-password");
    let Ok(LoginStep::Challenge(challenge)) = factors.login("alice", right, None).await else {
        panic!("an account with TOTP gets a challenge");
    };
    factors.verify(&challenge, "000000").await.unwrap_err();
    let alice = Some("alice".to_owned());
    assert_eq!(next(&mut events).await, ("login_failed", alice.clone()));
    for _ in 1..CHALLENGE_FAILURES {
        factors.verify(&challenge, "000000").await.unwrap_err();
        next(&mut events).await;
    }
    let limited = factors.verify(&challenge, "000000").await.unwrap_err();
    assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(next(&mut events).await, ("login_rate_limited", alice));
    fixture.running.shutdown().await.unwrap();
}
