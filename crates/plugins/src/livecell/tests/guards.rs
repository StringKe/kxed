use super::support::Fixture;
use axum::http::StatusCode;
use kxed_core::audit::Actor;
use kxed_core::testing::PluginHarness;
use serde_json::json;
use std::sync::atomic::Ordering;

fn actor(guard: &str, subject: &str) -> Actor {
    Actor::new(guard, subject).unwrap()
}

#[tokio::test]
async fn pages_bind_the_guard_of_their_path_and_commands_act_as_that_identity() {
    let mut fixture = Fixture::boot(PluginHarness::new()).await;
    fixture.browser.login("user", "7").await;
    fixture.browser.login("admin", "1").await;
    let admin = fixture.browser.open("/admin").await;
    let desk = fixture.browser.open("/desk").await;
    assert_eq!(
        (admin.guard.as_str(), desk.guard.as_str()),
        ("admin", "user")
    );

    // `/_livecell` 的 primary guard 是 user：admin 页的命令必须按回显的 guard 取身份。
    for guard in [None, Some("user")] {
        let (status, _) = fixture
            .browser
            .command(&admin, guard, "event", "go", None)
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{guard:?}");
    }
    let (status, body) = fixture
        .browser
        .command(&admin, Some("admin"), "event", "go", None)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _) = fixture
        .browser
        .command(&desk, Some("admin"), "event", "go", None)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = fixture
        .browser
        .command(&desk, None, "event", "go", None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(fixture.actors(), [actor("admin", "1"), actor("user", "7")]);
    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn an_anonymous_page_ignores_identities_of_other_guards() {
    let mut fixture = Fixture::boot(PluginHarness::new()).await;
    fixture.browser.login("user", "7").await;
    let admin = fixture.browser.open("/admin").await;
    assert_eq!(admin.guard, "admin");
    let (status, _) = fixture
        .browser
        .command(&admin, None, "event", "go", None)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = fixture
        .browser
        .command(&admin, Some("admin"), "event", "go", None)
        .await;
    assert_eq!(status, StatusCode::OK);
    // 登录用户属于另一个 guard，匿名 admin 页的回调不能记成该用户的操作。
    assert_eq!(fixture.actors(), [Actor::system()]);
    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn navigation_into_another_guard_reloads_the_whole_page() {
    let mut fixture = Fixture::boot(PluginHarness::new()).await;
    fixture.browser.login("user", "7").await;
    fixture.browser.login("admin", "1").await;
    let desk = fixture.browser.open("/desk").await;
    let (status, body) = fixture
        .browser
        .command(&desk, Some("user"), "navigate", "/admin?tab=1", None)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["page"], json!(desk.page));
    assert_eq!(
        body["effects"],
        json!([{"kind": "redirect", "url": "/admin?tab=1"}])
    );

    let (status, body) = fixture
        .browser
        .command(&desk, Some("user"), "navigate", "/desk/other", None)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_ne!(body["page"], json!(desk.page));
    assert!(
        body["effects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|effect| effect["kind"] == "navigate"),
        "{body}"
    );

    let admin = fixture.browser.open("/admin").await;
    let (status, body) = fixture
        .browser
        .command(&admin, Some("admin"), "event", "go", Some("/desk"))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let effects = body["effects"].as_array().unwrap();
    assert!(
        effects
            .iter()
            .any(|effect| *effect == json!({"kind": "redirect", "url": "/desk"})),
        "{body}"
    );
    assert!(
        !effects.iter().any(|effect| effect["kind"] == "navigate"),
        "{body}"
    );
    fixture.running.shutdown().await.unwrap();
}

/// AuthPlugin 按解码后的 `/admin/overview` 选 admin guard，页面与导航必须得出同一个 guard。
#[tokio::test]
async fn percent_encoded_paths_bind_the_guard_of_their_decoded_path() {
    let mut fixture = Fixture::boot(PluginHarness::new()).await;
    fixture.browser.login("user", "7").await;
    fixture.browser.login("admin", "1").await;
    let encoded = fixture.browser.open("/%61dmin/overview").await;
    assert_eq!(encoded.guard, "admin");
    let (status, body) = fixture
        .browser
        .command(&encoded, Some("admin"), "event", "go", None)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(fixture.actors(), [actor("admin", "1")]);

    let desk = fixture.browser.open("/desk").await;
    let (status, body) = fixture
        .browser
        .command(&desk, Some("user"), "navigate", "/%61dmin/overview", None)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["page"], json!(desk.page));
    assert_eq!(
        body["effects"],
        json!([{"kind": "redirect", "url": "/%61dmin/overview"}])
    );
    // 编码的 `/` 没有唯一解码，AuthPlugin 对这类首屏回 400，导航同样拒绝。
    let (status, body) = fixture
        .browser
        .command(&desk, Some("user"), "navigate", "/x%2Fy/overview", None)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    fixture.running.shutdown().await.unwrap();
}

/// user guard 放行 subject 1 访问 `/admin/other`，admin guard 拒绝：按默认 guard 裁决会放错人。
#[cfg(any(
    feature = "livecell-authz",
    all(feature = "livecell", feature = "authz")
))]
#[tokio::test]
async fn navigation_is_authorized_by_the_policies_of_the_viewer_guard() {
    let policy = |guard: Option<&str>, object: &str, object_match: &str, effect: &str| {
        let mut policy = json!({"principal": {"kind": "identity", "name": "1"}, "domain": "*", "object": object, "object_match": object_match, "action": "GET", "effect": effect});
        if let Some(guard) = guard {
            policy["guard"] = json!(guard);
        }
        policy
    };
    let authorization = json!({
        "public_paths": ["/_livecell", "/login"],
        "policies": [
            policy(Some("admin"), "/admin", "prefix", "allow"),
            policy(Some("admin"), "/admin/other", "exact", "deny"),
            policy(None, "/admin/other", "exact", "allow"),
        ],
    });
    let harness = PluginHarness::new()
        .config_override("authorization", authorization)
        .plugin(crate::authz::AuthorizationPlugin::new());
    let mut fixture = Fixture::boot(harness).await;
    fixture.browser.login("user", "1").await;
    fixture.browser.login("admin", "1").await;
    let admin = fixture.browser.open("/admin").await;
    let (status, body) = fixture
        .browser
        .command(&admin, Some("admin"), "navigate", "/admin/other", None)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, body) = fixture
        .browser
        .command(&admin, Some("admin"), "navigate", "/admin?tab=1", None)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_ne!(body["page"], json!(admin.page));
    fixture.running.shutdown().await.unwrap();
}

/// admin 认证存储故障时 admin 身份缺席但被标为不可用：命令回可重试的 503 而不是 403，浏览器不整页重载，其他 guard 的页面照常执行。
#[tokio::test]
async fn commands_answer_503_while_the_page_guard_store_is_unavailable() {
    let mut fixture = Fixture::boot(PluginHarness::new()).await;
    fixture.browser.login("user", "7").await;
    fixture.browser.login("admin", "1").await;
    let admin = fixture.browser.open("/admin").await;
    let desk = fixture.browser.open("/desk").await;

    fixture.outage.0.store(true, Ordering::SeqCst);
    let (status, body) = fixture
        .browser
        .command(&admin, Some("admin"), "event", "go", None)
        .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert_eq!(
        fixture.browser.upload(&admin, Some("admin")).await,
        StatusCode::SERVICE_UNAVAILABLE
    );
    let (status, body) = fixture
        .browser
        .command(&desk, Some("user"), "event", "go", None)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    fixture.outage.0.store(false, Ordering::SeqCst);
    let (status, body) = fixture
        .browser
        .command(&admin, Some("admin"), "event", "go", None)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(fixture.actors(), [actor("user", "7"), actor("admin", "1")]);
    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn uploads_act_as_the_identity_named_by_the_guard_header() {
    let mut fixture = Fixture::boot(PluginHarness::new()).await;
    fixture.browser.login("user", "7").await;
    fixture.browser.login("admin", "1").await;
    let admin = fixture.browser.open("/admin").await;
    assert_eq!(
        fixture.browser.upload(&admin, None).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        fixture.browser.upload(&admin, Some("user")).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        fixture.browser.upload(&admin, Some("admin")).await,
        StatusCode::OK
    );
    assert_eq!(fixture.actors(), [actor("admin", "1")]);
    fixture.running.shutdown().await.unwrap();
}
