//! 两步验证挑战失效（过期、没有挑战、签发后账户状态已变）是 401 `ChallengeExpired`，链接到登录页，不报这次没有输错的凭据；
//! service 放行之后、认证记录写入之前账户状态才变时，登录页按凭据错误留在表单上，挑战页作废挑战。

use super::support::{Fixture, Reply};
use axum::http::StatusCode;

const EXPIRED: &str =
    "The sign-in verification has expired or the account has changed; sign in again";

fn assert_expired(reply: &Reply) {
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{}", reply.html);
    assert!(reply.html.contains(EXPIRED), "{}", reply.html);
    assert!(
        !reply.html.contains("Invalid credentials"),
        "{}",
        reply.html
    );
    let extra = reply
        .html
        .split_once("class=\"kxed-result-extra\"")
        .expect("recovery")
        .1;
    assert!(extra.contains("href=\"/account/login\""), "{extra}");
}

#[tokio::test]
async fn a_challenge_voided_by_an_account_change_says_so_on_view_and_submit() {
    let mut fixture = Fixture::boot().await;
    fixture.directory.require_totp();
    fixture.browser.login().await;
    let page = fixture.browser.get("/account/challenge").await;
    assert_eq!(page.status, StatusCode::OK);
    fixture.directory.revoke();
    let submitted = fixture
        .browser
        .post(
            "/account/challenge",
            &page.csrf(),
            &[("code", "recovery-code")],
        )
        .await;
    assert_expired(&submitted);
    // 失效的挑战已从 session 删除，再打开挑战页是同一结论。
    assert_expired(&fixture.browser.get("/account/challenge").await);
    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn an_account_changed_after_the_password_check_keeps_the_sign_in_form() {
    let mut fixture = Fixture::boot().await;
    fixture.directory.revoke_after_next_acceptance();
    let rejected = fixture.browser.login().await;
    assert_eq!(
        rejected.status,
        StatusCode::UNAUTHORIZED,
        "{}",
        rejected.html
    );
    assert!(
        rejected.html.contains("Invalid credentials"),
        "{}",
        rejected.html
    );
    assert!(
        rejected.html.contains("action=\"/account/login\""),
        "{}",
        rejected.html
    );
    assert!(
        !rejected.html.contains("Your sign-in has ended"),
        "{}",
        rejected.html
    );
    let signed_in = fixture.browser.login().await;
    assert_eq!(signed_in.location.as_deref(), Some("/account/profile"));
    fixture.running.shutdown().await.unwrap();
}

/// 代码已被接受、签发却因账户状态已变被拒：挑战作废，不保留「继续登录」的入口。
#[tokio::test]
async fn an_account_changed_after_the_code_check_voids_the_challenge() {
    let mut fixture = Fixture::boot().await;
    fixture.directory.require_totp();
    fixture.browser.login().await;
    let page = fixture.browser.get("/account/challenge").await;
    fixture.directory.revoke_after_next_acceptance();
    let submitted = fixture
        .browser
        .post(
            "/account/challenge",
            &page.csrf(),
            &[("code", "recovery-code")],
        )
        .await;
    assert_expired(&submitted);
    assert!(
        !submitted.html.contains("Continue signing in"),
        "{}",
        submitted.html
    );
    assert_expired(&fixture.browser.get("/account/challenge").await);
    fixture.running.shutdown().await.unwrap();
}
