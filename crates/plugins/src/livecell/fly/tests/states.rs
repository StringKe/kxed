use super::service::CHALLENGE_FAILURES;
use super::support::{Fixture, Reply};
use kxed_core::http::StatusCode;

/// 第一个 class 列表含 `class_name` 的元素的开始标签。
fn element<'a>(html: &'a str, class_name: &str) -> Option<&'a str> {
    html.split('<')
        .filter_map(|part| part.split_once('>').map(|(tag, _)| tag))
        .find(|tag| {
            tag.split_once("class=\"")
                .and_then(|(_, rest)| rest.split_once('"'))
                .is_some_and(|(classes, _)| classes.split(' ').any(|class| class == class_name))
        })
}

fn tag<'a>(reply: &'a Reply, class_name: &str) -> &'a str {
    element(&reply.html, class_name).unwrap_or_else(|| panic!("{class_name}: {}", reply.html))
}

fn has_stylesheet(html: &str, filename: &str) -> bool {
    html.split('<')
        .filter_map(|part| part.split_once('>').map(|(tag, _)| tag))
        .any(|tag| {
            tag.starts_with("link ") && tag.contains("rel=\"stylesheet\"") && tag.contains(filename)
        })
}

fn assert_alert(reply: &Reply, kind: &str, role: &str, message: &str) {
    let alert = tag(reply, "kxed-alert");
    assert!(alert.contains(&format!("data-kind=\"{kind}\"")), "{alert}");
    assert!(alert.contains(&format!("role=\"{role}\"")), "{alert}");
    assert!(
        reply.html.contains(&format!(
            "<p class=\"kxed-alert-title\"><!--kx:t-->{message}<!--/kx:t--></p>"
        )),
        "{}",
        reply.html
    );
    assert!(
        has_stylesheet(&reply.html, "feedback.css"),
        "feedback style missing: {}",
        reply.html
    );
    assert!(
        element(&reply.html, "kxed-result").is_none(),
        "{}",
        reply.html
    );
}

/// 未知用户与错误密码得到同一个错误提示，登录表单保留且不回显密码。
#[tokio::test]
async fn a_rejected_sign_in_keeps_the_form_under_one_error_alert() {
    let mut fixture = Fixture::boot().await;
    let csrf = fixture.browser.get("/account/login").await.csrf();
    for username in ["alice", "mallory"] {
        let rejected = fixture
            .browser
            .post(
                "/account/login",
                &csrf,
                &[("username", username), ("password", "bad-password")],
            )
            .await;
        assert_eq!(rejected.status, StatusCode::UNAUTHORIZED);
        assert_alert(&rejected, "error", "alert", "Invalid credentials");
        assert!(rejected.html.contains("action=\"/account/login\""));
        assert!(rejected.html.contains(&format!("value=\"{username}\"")));
        assert!(!rejected.html.contains("bad-password"));
    }
    fixture.running.shutdown().await.unwrap();
}

/// 账户页与 Panel 页同一份同步配色脚本：访客在后台选过的明暗方案在登录页也生效，且在不加载 Livecell runtime 时仍由该脚本执行原生表单防重复提交。
#[tokio::test]
async fn the_sign_in_page_loads_the_theme_script() {
    let mut fixture = Fixture::boot().await;
    let page = fixture.browser.get("/account/login").await;
    assert!(
        page.html.contains(r#"data-kxed-submit-guard="true""#),
        "{}",
        page.html
    );
    assert!(
        !page.html.contains("runtime.js") && !page.html.contains("kxed-ui-extras.js"),
        "login page should stay without full runtime scripts: {}",
        page.html
    );
    let src = crate::livecell::tests::theme_script::theme_src(&page.html)
        .unwrap_or_else(|| panic!("no theme script in {}", page.html));
    let script = fixture.browser.get(&src).await;
    assert_eq!(script.status, StatusCode::OK);
    assert!(script.html.contains("data-kxed-theme"), "{}", script.html);
    assert!(
        script.html.contains("data-kxed-submit-guard")
            && script.html.contains("data-kxed-submitting"),
        "{}",
        script.html
    );
    fixture.running.shutdown().await.unwrap();
}

/// 挑战被限流是等待后重试的警告，不能显示成验证码错误，代码输入框仍可用。
#[tokio::test]
async fn a_rate_limited_challenge_shows_a_warning_above_the_code_form() {
    let mut fixture = Fixture::boot().await;
    fixture.directory.require_totp();
    fixture.browser.login().await;
    let csrf = fixture.browser.get("/account/challenge").await.csrf();
    for _ in 0..CHALLENGE_FAILURES {
        let rejected = fixture
            .browser
            .post("/account/challenge", &csrf, &[("code", "wrong-code")])
            .await;
        assert_eq!(rejected.status, StatusCode::UNAUTHORIZED);
        assert_alert(&rejected, "error", "alert", "Invalid credentials");
    }
    let limited = fixture
        .browser
        .post("/account/challenge", &csrf, &[("code", "wrong-code")])
        .await;
    assert_eq!(limited.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(limited.retry_after.as_deref(), Some("30"));
    assert_alert(
        &limited,
        "warning",
        "alert",
        "Too many attempts; try again later",
    );
    assert!(limited.html.contains("name=\"code\""), "{}", limited.html);
    fixture.running.shutdown().await.unwrap();
}

/// 切换到不是成员的租户留在账户页：404 与「不是成员」的提示在页首，其余表单照常可用。
#[tokio::test]
async fn a_switch_to_a_tenant_without_membership_reports_inline_on_the_account_page() {
    let mut fixture = Fixture::boot().await;
    fixture.browser.login().await;
    let profile = fixture.browser.get("/account/profile").await;
    let denied = fixture
        .browser
        .post("/account/tenant", &profile.csrf(), &[("tenant", "beta")])
        .await;
    assert_eq!(denied.status, StatusCode::NOT_FOUND);
    assert_alert(
        &denied,
        "error",
        "alert",
        "The account is not a member of this tenant",
    );
    assert!(denied.html.contains("action=\"/account/tenant\""));
    assert!(denied.html.contains("action=\"/account/logout\""));
    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_saved_profile_shows_a_success_status() {
    let mut fixture = Fixture::boot().await;
    fixture.browser.login().await;
    let profile = fixture.browser.get("/account/profile").await;
    let saved = fixture
        .browser
        .post(
            "/account/profile",
            &profile.csrf(),
            &[("display_name", "Alice Updated")],
        )
        .await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER);
    let page = fixture.browser.get("/account/profile").await;
    assert_eq!(page.status, StatusCode::OK);
    assert_alert(&page, "success", "status", "Profile saved");
    let again = fixture.browser.get("/account/profile").await;
    assert!(
        element(&again.html, "kxed-alert").is_none(),
        "{}",
        again.html
    );
    fixture.running.shutdown().await.unwrap();
}

/// 回不到表单的失败换成结论页：表单过期是 403 并给出刷新登录页的入口，没有待完成挑战是挑战失效的错误结论并给出重新登录的入口。
#[tokio::test]
async fn terminal_failures_render_a_result_with_a_recovery_link() {
    let mut fixture = Fixture::boot().await;
    fixture.browser.get("/account/login").await;
    let forbidden = fixture
        .browser
        .post(
            "/account/login",
            "forged",
            &[("username", "alice"), ("password", "correct-password")],
        )
        .await;
    let expired = fixture.browser.get("/account/challenge").await;
    for (reply, status, token, role, title, recovery) in [
        (
            &forbidden,
            StatusCode::FORBIDDEN,
            "403",
            "status",
            "This page has expired; reload it and submit again",
            "Reload the page",
        ),
        (
            &expired,
            StatusCode::UNAUTHORIZED,
            "error",
            "alert",
            "The sign-in verification has expired or the account has changed; sign in again",
            "Sign in again",
        ),
    ] {
        assert_eq!(reply.status, status);
        assert_eq!(reply.retry_after, None, "terminal failures are not retried");
        let result = tag(reply, "kxed-result");
        assert!(
            result.contains(&format!("data-status=\"{token}\"")),
            "{result}"
        );
        assert!(result.contains(&format!("role=\"{role}\"")), "{result}");
        assert!(
            reply.html.contains(&format!(
                "<h2 class=\"kxed-result-title\"><!--kx:t-->{title}<!--/kx:t--></h2>"
            )),
            "{}",
            reply.html
        );
        let extra = reply
            .html
            .split_once("class=\"kxed-result-extra\"")
            .expect("recovery")
            .1;
        assert!(extra.contains("href=\"/account/login\""), "{extra}");
        assert!(extra.contains(recovery), "{extra}");
        assert!(
            has_stylesheet(&reply.html, "feedback.css"),
            "feedback style missing: {}",
            reply.html
        );
        assert!(
            element(&reply.html, "kxed-alert").is_none(),
            "{}",
            reply.html
        );
        assert!(!reply.html.contains("<form"), "{}", reply.html);
    }
    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn the_sign_out_page_only_confirms_and_the_post_signs_out() {
    let mut fixture = Fixture::boot().await;
    let anonymous = fixture.browser.get("/account/logout").await;
    assert_eq!(anonymous.location.as_deref(), Some("/account/login"));
    fixture.browser.login().await;
    let viewer = fixture.viewer().await;
    let confirm = fixture.browser.get("/account/logout").await;
    assert_eq!(confirm.status, StatusCode::OK);
    assert!(
        confirm.html.contains("action=\"/account/logout\""),
        "{}",
        confirm.html
    );
    assert!(fixture.accounts.is_session_valid(&viewer).await.unwrap());
    // 伪造或缺失 CSRF 的跨站 POST /account/logout 必须拒绝，绝不登出当前会话。
    let bad_csrf = fixture
        .browser
        .post("/account/logout", "forged-csrf-token", &[])
        .await;
    assert_eq!(bad_csrf.status, StatusCode::FORBIDDEN);
    assert!(fixture.accounts.is_session_valid(&viewer).await.unwrap());
    let missing_csrf = fixture.browser.post("/account/logout", "", &[]).await;
    assert_eq!(missing_csrf.status, StatusCode::FORBIDDEN);
    assert!(fixture.accounts.is_session_valid(&viewer).await.unwrap());
    let signed_out = fixture
        .browser
        .post("/account/logout", &confirm.csrf(), &[])
        .await;
    assert_eq!(signed_out.location.as_deref(), Some("/account/login"));
    assert!(!fixture.accounts.is_session_valid(&viewer).await.unwrap());
    fixture.running.shutdown().await.unwrap();
}

/// 登录中的会话不再成立后，下一次账户表单提交是 401 的登录已结束结论，链接到登录页，不报这次没输入过的凭据错误。
/// 夹具换安全戳（改密、停用与删除账户都让会话校验这样失败）与撤销认证记录两条路径结论相同；真实 service 的停用与删除见 `seaorm` 用例。
#[tokio::test]
async fn a_changed_stamp_or_revoked_record_ends_the_sign_in_instead_of_reporting_invalid_credentials()
 {
    let mut fixture = Fixture::boot().await;
    for revoke_records in [false, true] {
        fixture.browser.login().await;
        let profile = fixture.browser.get("/account/profile").await;
        if revoke_records {
            let installed = fixture.accounts.installed().unwrap();
            installed
                .auth
                .revoke("alice", crate::auth::RevokeScope::All)
                .await
                .unwrap();
        } else {
            fixture.directory.revoke();
        }
        let ended = fixture
            .browser
            .post(
                "/account/profile",
                &profile.csrf(),
                &[("display_name", "Alice")],
            )
            .await;
        assert_eq!(ended.status, StatusCode::UNAUTHORIZED, "{revoke_records}");
        assert!(
            ended.html.contains("Your sign-in has ended"),
            "{}",
            ended.html
        );
        assert!(
            !ended.html.contains("Invalid credentials"),
            "{}",
            ended.html
        );
        let extra = ended
            .html
            .split_once("class=\"kxed-result-extra\"")
            .expect("recovery")
            .1;
        assert!(extra.contains("href=\"/account/login\""), "{extra}");
        assert!(extra.contains("Sign in again"), "{extra}");
        let page = fixture.browser.get("/account/profile").await;
        assert_eq!(page.location.as_deref(), Some("/account/login"));
    }
    fixture.running.shutdown().await.unwrap();
}
