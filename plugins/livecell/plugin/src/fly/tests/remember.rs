//! Fly 登录页的「记住我」：勾选后认证记录取 `remember_lifetime` 且不闲置过期，不勾选保持缺省期限。

use super::support::Fixture;
use kxed_plugin_auth::AuthSessions;

const DAY: i64 = 86_400;

/// `totp` 为真时账户开启了两步验证：勾选在挑战页通过后才生效。
async fn login(remember: bool, totp: bool) -> (i64, u64) {
    let mut fixture = Fixture::boot().await;
    if totp {
        fixture.directory.require_totp();
    }
    let page = fixture.browser.get("/account/login").await;
    let mut fields = vec![("username", "alice"), ("password", "correct-password")];
    if remember {
        fields.push(("remember", "1"));
    }
    let reply = fixture
        .browser
        .post("/account/login", &page.csrf(), &fields)
        .await;
    assert!(reply.location.is_some(), "{}", reply.html);
    if totp {
        let challenge = fixture.browser.get("/account/challenge").await;
        let reply = fixture
            .browser
            .post(
                "/account/challenge",
                &challenge.csrf(),
                &[("code", "recovery-code")],
            )
            .await;
        assert!(reply.location.is_some(), "{}", reply.html);
    }
    assert!(fixture.browser.get("/who").await.html.contains("alice"));
    let sessions = fixture.running.state::<AuthSessions>().unwrap();
    let info = sessions
        .sessions("alice")
        .await
        .unwrap()
        .into_iter()
        .next()
        .expect("one browser session");
    fixture.running.shutdown().await.unwrap();
    (info.expires_at - info.created_at, info.idle_seconds)
}

#[tokio::test]
async fn remember_me_extends_the_browser_session_only_when_checked() {
    for totp in [false, true] {
        assert_eq!(login(true, totp).await, (30 * DAY, 0), "totp={totp}");
        assert_eq!(login(false, totp).await, (DAY, 1_800), "totp={totp}");
    }
}
