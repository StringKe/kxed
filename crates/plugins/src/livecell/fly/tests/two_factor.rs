//! 网页挑战页与 JSON 两步登录（`FlyTwoFactor`）的第二步失败计在账户行上的同一份计数：两个入口交替输错，合计第 6 次被拒，满额后哪个入口提交正确的码都不放行。

use super::seaorm::{PASSWORD, TOTP_KEY, database, plugin};
use super::support::{Browser, Reply};
use crate::auth::{LoginStep, TOTP_STEP_SECONDS, TotpSecret};
use crate::livecell::{AppCtxLivecell, FlyAccounts, FlyTwoFactor};
use kxed_core::SecretString;
use kxed_core::http::StatusCode;
use kxed_livecell::fly::account::NewAccount;
use std::time::UNIX_EPOCH;

/// 不是 6 位数字也不是恢复码格式：两个入口都按码不符计一次失败，不会碰巧等于当前的 TOTP 码。
const WRONG: &str = "not-a-code";

async fn json_challenge(factors: &FlyTwoFactor) -> String {
    let step = factors.login("dave", SecretString::from(PASSWORD), None);
    let Ok(LoginStep::Challenge(challenge)) = step.await else {
        panic!("an account with TOTP gets a challenge");
    };
    challenge
}

async fn web_challenge(browser: &mut Browser) {
    let page = browser.get("/account/login").await;
    let credentials = [("username", "dave"), ("password", PASSWORD)];
    let signed = browser
        .post("/account/login", &page.csrf(), &credentials)
        .await;
    assert_eq!(signed.location.as_deref(), Some("/account/challenge"));
}

async fn web_submit(browser: &mut Browser, code: &str) -> Reply {
    let page = browser.get("/account/challenge").await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.html);
    browser
        .post("/account/challenge", &page.csrf(), &[("code", code)])
        .await
}

#[tokio::test]
async fn web_and_json_two_factor_failures_share_one_count() {
    let app_key =
        "ASdJc5G/2QMhR3mTse8JI0FnidPxHzlDYYfZ8xEvSWOB58kzEX9Zg+HHORNxr4njwScJU7Gf+cMhB1mzke/JIw=="
            .to_owned();
    let mut running = database()
        .config_override("app.key", app_key.as_str())
        .config_override("fly.accounts.totp_key", TOTP_KEY)
        .bundle(plugin())
        .boot_http(kxed_core::http::Router::new(), None)
        .await
        .unwrap();
    let accounts = running.require_state::<FlyAccounts>().unwrap();
    let admin = accounts.admin().unwrap();
    let account = NewAccount {
        username: "dave",
        display_name: "Dave",
        password: PASSWORD,
    };
    let dave = admin.create_user(account).await.unwrap();
    let secret = TotpSecret::from_bytes(b"kxed-fly-shared-fail").unwrap();
    admin.import_totp(dave, secret.as_bytes()).await.unwrap();
    let factors = running.app().fly_two_factor().unwrap();
    let mut browser = Browser {
        router: running.http().unwrap(),
        cookie: None,
    };
    web_challenge(&mut browser).await;
    let challenge = json_challenge(&factors).await;

    for attempt in 1..=5 {
        if attempt % 2 == 1 {
            let refused = web_submit(&mut browser, WRONG).await;
            assert_eq!(refused.status, StatusCode::UNAUTHORIZED, "{attempt}");
        } else {
            let refused = factors.verify(&challenge, WRONG).await.unwrap_err();
            assert_eq!(refused.code(), Some("invalid_two_factor"), "{attempt}");
        }
    }
    let now = kxed_core::clock::now().duration_since(UNIX_EPOCH).unwrap();
    let code = secret.code(now.as_secs() as i64 / TOTP_STEP_SECONDS);
    let limited = factors.verify(&challenge, &code).await.unwrap_err();
    assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(limited.code(), Some("rate_limited"));
    let limited = web_submit(&mut browser, &code).await;
    assert_eq!(
        limited.status,
        StatusCode::TOO_MANY_REQUESTS,
        "{}",
        limited.html
    );
    running.shutdown().await.unwrap();
}
