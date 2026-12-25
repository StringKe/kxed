//! 两步验证挑战不再成立（过期、没有挑战、签发后账户状态已变、service 核对时拒绝）是 401 `ChallengeInvalid`，链接到登录页，不报这次没有输错的凭据；service 放行之后、认证记录写入之前账户状态才变时，登录页按凭据错误留在表单上，挑战页作废挑战。

use super::support::{Fixture, Reply};
use kxed_core::http::StatusCode;

const INVALID: &str =
    "The sign-in verification has expired or the account has changed; sign in again";

fn assert_invalid(reply: &Reply) {
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{}", reply.html);
    assert!(reply.html.contains(INVALID), "{}", reply.html);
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

/// 登录到挑战页，返回挑战表单。
async fn challenged(fixture: &mut Fixture) -> Reply {
    fixture.directory.require_totp();
    fixture.browser.login().await;
    let page = fixture.browser.get("/account/challenge").await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.html);
    page
}

async fn submit_code(fixture: &mut Fixture, page: &Reply) -> Reply {
    fixture
        .browser
        .post(
            "/account/challenge",
            &page.csrf(),
            &[("code", "recovery-code")],
        )
        .await
}

#[tokio::test]
async fn a_challenge_voided_by_an_account_change_says_so_on_view_and_submit() {
    let mut fixture = Fixture::boot().await;
    let page = challenged(&mut fixture).await;
    fixture.directory.revoke();
    assert_invalid(&submit_code(&mut fixture, &page).await);
    // 失效的挑战已从 session 删除，再打开挑战页是同一结论。
    assert_invalid(&fixture.browser.get("/account/challenge").await);
    fixture.running.shutdown().await.unwrap();
}

/// 超过 `fly.accounts.challenge_lifetime` 的挑战：直接将 session 里的到期时刻置为 0，不等真实时钟。
#[tokio::test]
async fn a_challenge_past_its_lifetime_is_invalid_on_submit_and_view() {
    let mut fixture = Fixture::boot().await;
    let page = challenged(&mut fixture).await;
    let expired = fixture.browser.get("/expire-challenge").await;
    assert_eq!(expired.status, StatusCode::NO_CONTENT, "{}", expired.html);
    assert_invalid(&submit_code(&mut fixture, &page).await);
    assert_invalid(&fixture.browser.get("/account/challenge").await);
    fixture.running.shutdown().await.unwrap();
}

/// service 的 `challenge` 在核对时才发现安全戳已换而返回 `Denied`：挑战作废，不留在表单上显示 403。
#[tokio::test]
async fn a_challenge_the_service_denies_is_voided() {
    let mut fixture = Fixture::boot().await;
    let page = challenged(&mut fixture).await;
    fixture.directory.deny_next_challenge();
    let submitted = submit_code(&mut fixture, &page).await;
    assert_invalid(&submitted);
    assert!(
        !submitted.html.contains("action=\"/account/challenge\""),
        "{}",
        submitted.html
    );
    assert_invalid(&fixture.browser.get("/account/challenge").await);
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
    let page = challenged(&mut fixture).await;
    fixture.directory.revoke_after_next_acceptance();
    let submitted = submit_code(&mut fixture, &page).await;
    assert_invalid(&submitted);
    assert!(
        !submitted.html.contains("Continue signing in"),
        "{}",
        submitted.html
    );
    assert_invalid(&fixture.browser.get("/account/challenge").await);
    fixture.running.shutdown().await.unwrap();
}
