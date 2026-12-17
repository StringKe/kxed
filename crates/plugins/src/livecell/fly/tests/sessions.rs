//! 账户中心登录设备与活跃会话管理页（`/account/sessions`）端到端 HTTP 集成测试：
//! 覆盖未登录跳转、profile 入口、活跃会话展示与当前设备标记、UA 解析与 XSS 转义、本地时间属性、
//! 单条吊销、禁止自踢、跨用户越权吊销被拒、退出其他所有设备保留当前会话与 API Token、CSRF 防护及多语言。

use super::support::{Browser, Fixture};
use crate::auth::{
    AppCtxAuth, AuthAudit, AuthKind, AuthPrincipal, AuthSessionInfo, AuthStore, LoginOptions,
    LoginPolicy, MemoryAuthStore, StoredAuthSession,
};
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use kxed_core::audit::{Actor, ActorIdKind};
use std::net::IpAddr;
use std::sync::Arc;
use std::time::UNIX_EPOCH;
use tower::ServiceExt;

async fn login_with_ua(browser: &mut Browser, ua: &str) {
    let login_page = browser.get("/account/login").await;
    assert_eq!(login_page.status, StatusCode::OK);
    let csrf = login_page.csrf();
    let body = format!(
        "csrf={}&username=alice&password=correct-password",
        percent_encoding::utf8_percent_encode(&csrf, percent_encoding::NON_ALPHANUMERIC)
    );
    let mut request = Request::builder()
        .method("POST")
        .uri("/account/login")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(header::USER_AGENT, ua);
    if let Some(cookie) = &browser.cookie {
        request = request.header(header::COOKIE, cookie);
    }
    let response = browser
        .router
        .clone()
        .oneshot(request.body(Body::from(body)).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    for set in response.headers().get_all(header::SET_COOKIE) {
        let pair = set.to_str().unwrap().split(';').next().unwrap();
        let name = pair.split('=').next().unwrap();
        let mut jar: Vec<&str> = browser.cookie.as_deref().map_or_else(Vec::new, |jar| {
            jar.split("; ")
                .filter(|kept| kept.split('=').next() != Some(name))
                .collect()
        });
        jar.push(pair);
        browser.cookie = Some(jar.join("; "));
    }
}

#[tokio::test]
async fn sessions_page_lists_active_devices_marks_current_and_escapes_ua() {
    let mut fixture = Fixture::new_localized().await;
    // 未登录访问重定向到登录页
    let anon = fixture.browser.get("/account/sessions").await;
    assert_eq!(anon.status, StatusCode::SEE_OTHER);
    assert_eq!(anon.location.as_deref(), Some("/account/login"));

    let chrome_mac =
        "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) Chrome/131.0.0.0 Safari/537.36";
    login_with_ua(&mut fixture.browser, chrome_mac).await;

    // /account/profile 包含活跃会话入口
    let profile = fixture.browser.get("/account/profile").await;
    assert_eq!(profile.status, StatusCode::OK);
    assert!(
        profile.html.contains("/account/sessions"),
        "{}",
        profile.html
    );

    // 第二个设备：包含恶意 XSS 载荷的 iPhone UA
    let mut second = Browser {
        router: fixture.running.http().unwrap(),
        cookie: None,
    };
    let xss_ua =
        "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0) Safari/604.1 <script>alert('xss')</script>";
    login_with_ua(&mut second, xss_ua).await;

    // 签发一条 PAT（不应出现在浏览器登录设备列表中）
    let auth = fixture.running.app().auth_sessions().unwrap();
    let viewer = fixture.viewer().await;
    let subject = viewer.subject().unwrap().to_owned();
    let pat = auth
        .issue_token(
            AuthPrincipal::new(subject.clone()).with_security_stamp("1"),
            LoginOptions {
                device: "ci-bot".to_owned(),
                ip: Some("10.0.0.9".parse::<IpAddr>().unwrap()),
                ..LoginOptions::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(pat.session.kind, AuthKind::Token);

    let page = fixture.browser.get("/account/sessions").await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.html);
    assert!(page.html.contains("Chrome · macOS"), "{}", page.html);
    assert!(page.html.contains("Safari · iPhone"), "{}", page.html);
    assert!(page.html.contains("Current device"), "{}", page.html);
    assert!(
        page.html.contains("kxed-brand") && page.html.contains("Account center"),
        "{}",
        page.html
    );
    assert_eq!(
        page.html.matches("aria-current=\"page\"").count(),
        1,
        "sessions page must highlight exactly one active sub-navigation item: {}",
        page.html
    );
    assert!(
        page.html.contains("data-livecell-local-time=\"datetime\"")
            && !page.html.contains(" UTC</time>"),
        "sessions timestamps must use local-time hook without hardcoded UTC text: {}",
        page.html
    );
    assert!(
        page.html.contains("kxed-fly-sessions-table-wrap")
            && page.html.contains("overflow-x: auto"),
        "{}",
        page.html
    );
    // 必须通过资产上浮引入 Badge 样式表，且当前设备为语义徽章，不再裸铺多行原始 UA
    assert!(
        page.html.contains("data-display.css") && page.html.contains("rel=\"stylesheet\""),
        "{}",
        page.html
    );
    assert!(
        page.html.contains("kxed-badge kxed-color-success"),
        "{}",
        page.html
    );
    assert!(!page.html.contains("kxed-fly-sessions-ua"), "{}", page.html);
    assert!(
        page.html.contains(&format!("title=\"{chrome_mac}\"")),
        "{}",
        page.html
    );
    assert!(
        page.html.contains("data-livecell-local-time=\"datetime\""),
        "{}",
        page.html
    );
    // XSS 严格转义，不得出现未转义 <script>
    assert!(!page.html.contains("<script>alert"), "{}", page.html);
    assert!(page.html.contains("&lt;script&gt;alert"), "{}", page.html);
    // PAT 不出现在设备会话列表中
    assert!(!page.html.contains("ci-bot"), "{}", page.html);

    // 中文语言协商校验：统一侧栏无「登录会话」重复项，当前页高亮
    let zh_profile = fixture
        .browser
        .get_in("/account/profile?return_to=/t/alpha/work", "zh-CN")
        .await;
    assert_eq!(zh_profile.status, StatusCode::OK);
    assert!(zh_profile.html.contains("个人中心"), "{}", zh_profile.html);
    let zh_profile_subnav = zh_profile
        .html
        .split("<nav class=\"kxed-sub-navigation\"")
        .nth(1)
        .and_then(|rest| rest.split("</nav>").next())
        .unwrap_or("");
    assert!(
        !zh_profile_subnav.contains("登录会话"),
        "导航不应出现与登录设备重复的「登录会话」: {zh_profile_subnav}",
    );
    assert!(
        zh_profile
            .html
            .contains("href=\"/account/sessions?return_to=%2Ft%2Falpha%2Fwork\""),
        "{}",
        zh_profile.html
    );

    let zh = fixture.browser.get_in("/account/sessions", "zh-CN").await;
    assert_eq!(zh.status, StatusCode::OK);
    assert!(zh.html.contains("个人中心"), "{}", zh.html);
    assert!(zh.html.contains("登录设备"), "{}", zh.html);
    assert!(
        zh.html.contains("aria-current=\"page\"") && zh.html.contains("href=\"/account/sessions\""),
        "{}",
        zh.html
    );
    assert_eq!(
        zh.html.matches("aria-current=\"page\"").count(),
        1,
        "{}",
        zh.html
    );
    assert!(zh.html.contains("当前设备"), "{}", zh.html);
    assert!(zh.html.contains("退出其他设备"), "{}", zh.html);

    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn revoking_single_session_enforces_ownership_csrf_and_protects_current() {
    let store = Arc::new(MemoryAuthStore::new(256).unwrap());
    let mut fixture = Fixture::with_auth_store(store.clone()).await;
    login_with_ua(
        &mut fixture.browser,
        "Mozilla/5.0 (Macintosh; Intel Mac OS X) Chrome/131.0.0.0 Safari/537.36",
    )
    .await;
    let current = fixture.viewer().await;
    let current_id = current.auth_session().unwrap().to_owned();

    let mut other_browser = Browser {
        router: fixture.running.http().unwrap(),
        cookie: None,
    };
    login_with_ua(
        &mut other_browser,
        "Mozilla/5.0 (Windows NT 10.0) Firefox/132.0",
    )
    .await;

    let auth = fixture.running.app().auth_sessions().unwrap();
    let subject = current.subject().unwrap().to_owned();
    let all_sessions = auth.sessions(&subject).await.unwrap();
    let other_id = all_sessions
        .iter()
        .find(|s| s.kind == AuthKind::Session && s.id != current_id)
        .expect("second session exists")
        .id
        .clone();

    // 往同一 AuthStore 注入另一个用户 bob 的活跃浏览器会话，验证跨用户越权吊销被拒
    let now = kxed_core::clock::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let bob_session_id = "bob_other_user_session_0123456789abcdef".to_owned();
    let bob_record = StoredAuthSession {
        info: AuthSessionInfo {
            id: bob_session_id.clone(),
            guard: auth.guard().clone(),
            subject: "bob".to_owned(),
            tenant: None,
            kind: AuthKind::Session,
            device: String::new(),
            abilities: vec!["*".to_owned()],
            created_at: now,
            created_at_ms: 0,
            expires_at: now + 3600,
            last_seen_at: now,
            idle_secs: 0,
            remember: false,
            impersonator: None,
            ip: None,
            user_agent: None,
            amr: Vec::new(),
        },
        principal: AuthPrincipal::new("bob"),
        token_hash: None,
        cookie_id: Some("bob-cookie".to_owned()),
    };
    let audit = AuthAudit {
        now,
        by: Actor::system().stamp(ActorIdKind::Varchar(64)).unwrap(),
        retention_secs: 0,
    };
    store
        .issue(bob_record, LoginPolicy::Concurrent, 16, &audit)
        .await
        .unwrap();

    // 签发一条 Alice 自己的 PAT，验证不能通过会话管理接口误删 API Token
    let pat = auth
        .issue_token(
            AuthPrincipal::new(subject.clone()).with_security_stamp("1"),
            LoginOptions {
                device: "ci-pat".to_owned(),
                ..LoginOptions::default()
            },
        )
        .await
        .unwrap();

    let page = fixture.browser.get("/account/sessions").await;
    let csrf = page.csrf();

    // 1) 错误 CSRF 被拒 403
    let bad_csrf = fixture
        .browser
        .post(
            "/account/sessions/revoke",
            "wrong-csrf-token",
            &[("session_id", &other_id)],
        )
        .await;
    assert_eq!(bad_csrf.status, StatusCode::FORBIDDEN);
    assert!(auth.session(&other_id).await.unwrap().is_some());

    // 2) 试图吊销当前设备被拒 422
    let self_revoke = fixture
        .browser
        .post(
            "/account/sessions/revoke",
            &csrf,
            &[("session_id", &current_id)],
        )
        .await;
    assert_eq!(self_revoke.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(auth.session(&current_id).await.unwrap().is_some());

    // 3) 跨用户越权吊销被拒 404，bob 会话保持有效
    let cross_user = fixture
        .browser
        .post(
            "/account/sessions/revoke",
            &csrf,
            &[("session_id", &bob_session_id)],
        )
        .await;
    assert_eq!(cross_user.status, StatusCode::NOT_FOUND);
    assert_eq!(store.list("bob", now).await.unwrap().len(), 1);

    // 4) 不能通过会话管理路由吊销 PAT（AuthKind::Token），返回 404 且 PAT 仍有效
    let wrong_kind = fixture
        .browser
        .post(
            "/account/sessions/revoke",
            &csrf,
            &[("session_id", &pat.session.id)],
        )
        .await;
    assert_eq!(wrong_kind.status, StatusCode::NOT_FOUND);
    assert!(auth.session(&pat.session.id).await.unwrap().is_some());

    // 5) 正常吊销自己的另一个设备成功
    let ok = fixture
        .browser
        .post(
            "/account/sessions/revoke",
            &csrf,
            &[("session_id", &other_id)],
        )
        .await;
    assert_eq!(ok.status, StatusCode::SEE_OTHER);
    assert_eq!(ok.location.as_deref(), Some("/account/sessions"));
    assert!(auth.session(&other_id).await.unwrap().is_none());
    assert!(auth.session(&current_id).await.unwrap().is_some());

    // 另一台设备再访问受保护页已被踢下线
    let kicked = other_browser.get("/account/sessions").await;
    assert_eq!(kicked.status, StatusCode::SEE_OTHER);
    assert_eq!(kicked.location.as_deref(), Some("/account/login"));

    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn revoke_others_keeps_current_session_and_api_tokens() {
    let mut fixture = Fixture::boot().await;
    login_with_ua(
        &mut fixture.browser,
        "Mozilla/5.0 (Macintosh; Intel Mac OS X) Chrome/131.0.0.0 Safari/537.36",
    )
    .await;
    let current = fixture.viewer().await;
    let current_id = current.auth_session().unwrap().to_owned();
    let subject = current.subject().unwrap().to_owned();

    // 再登录两台其他设备
    let mut dev2 = Browser {
        router: fixture.running.http().unwrap(),
        cookie: None,
    };
    login_with_ua(&mut dev2, "Mozilla/5.0 (iPhone) Safari/604.1").await;
    let mut dev3 = Browser {
        router: fixture.running.http().unwrap(),
        cookie: None,
    };
    login_with_ua(&mut dev3, "Mozilla/5.0 (X11; Linux x86_64) Firefox/132.0").await;

    // 签发一条 PAT，验证退出其他设备不会误杀 PAT
    let auth = fixture.running.app().auth_sessions().unwrap();
    let pat = auth
        .issue_token(
            AuthPrincipal::new(subject.clone()).with_security_stamp("1"),
            LoginOptions {
                device: "automation".to_owned(),
                ..LoginOptions::default()
            },
        )
        .await
        .unwrap();

    let page = fixture.browser.get("/account/sessions").await;
    let csrf = page.csrf();

    // 错误 CSRF 被拒
    let bad = fixture
        .browser
        .post("/account/sessions/revoke-others", "bad-csrf", &[])
        .await;
    assert_eq!(bad.status, StatusCode::FORBIDDEN);

    // 正常退出其他所有设备
    let ok = fixture
        .browser
        .post("/account/sessions/revoke-others", &csrf, &[])
        .await;
    assert_eq!(ok.status, StatusCode::SEE_OTHER);
    assert_eq!(ok.location.as_deref(), Some("/account/sessions"));

    let remaining = auth.sessions(&subject).await.unwrap();
    let remaining_sessions: Vec<_> = remaining
        .iter()
        .filter(|s| s.kind == AuthKind::Session)
        .collect();
    assert_eq!(remaining_sessions.len(), 1);
    assert_eq!(remaining_sessions[0].id, current_id);
    // PAT 仍然有效
    assert!(remaining.iter().any(|s| s.id == pat.session.id));

    // 当前设备仍然可以正常打开页面并看到成功提示
    let after = fixture.browser.get("/account/sessions").await;
    assert_eq!(after.status, StatusCode::OK);
    assert!(
        after.html.contains("Signed out all other devices"),
        "{}",
        after.html
    );

    fixture.running.shutdown().await.unwrap();
}
