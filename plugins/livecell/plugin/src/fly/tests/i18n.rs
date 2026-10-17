//! 账户页按请求语言渲染：`Accept-Language` 在 `livecell.i18n.supported` 里协商，协商不到时用默认语言。

use super::support::Fixture;
use axum::http::StatusCode;

#[tokio::test]
async fn account_pages_render_in_the_negotiated_language() {
    let mut fixture = Fixture::localized().await;
    let english = fixture.browser.get("/account/login").await;
    assert!(english.html.contains("Remember me"), "{}", english.html);
    assert!(english.html.contains("lang=\"en\""), "{}", english.html);

    let login = fixture
        .browser
        .get_in("/account/login", "zh-CN,zh;q=0.9,en;q=0.5")
        .await;
    assert_eq!(login.status, StatusCode::OK);
    for text in ["登录", "用户名", "密码", "记住我", "lang=\"zh-CN\""] {
        assert!(login.html.contains(text), "{text}: {}", login.html);
    }
    assert!(!login.html.contains("Sign in"), "{}", login.html);
    assert!(!login.html.contains("Remember me"), "{}", login.html);

    let expired = fixture.browser.get_in("/account/challenge", "zh-CN").await;
    assert_eq!(expired.status, StatusCode::UNAUTHORIZED);
    for text in ["验证已过期或账户状态已变化", "重新登录", "账户操作未完成"]
    {
        assert!(expired.html.contains(text), "{text}: {}", expired.html);
    }

    fixture.browser.login().await;
    let profile = fixture.browser.get_in("/account/profile", "zh-CN").await;
    for text in ["账户", "保存资料", "修改密码", "两步验证", "退出登录"] {
        assert!(profile.html.contains(text), "{text}: {}", profile.html);
    }
    assert!(!profile.html.contains("Save profile"), "{}", profile.html);
    let french = fixture.browser.get_in("/account/profile", "fr").await;
    assert!(french.html.contains("Save profile"), "{}", french.html);
    fixture.running.shutdown().await.unwrap();
}
