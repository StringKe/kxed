//! `App::policy` 与 `App::gate_before` 经真实 App 与 `AuthPlugin`：handler 里 `ctx.authorize` 的四种结论各回对应状态码，before 规则先于 Policy 生效，未登记的资源类型回 500 `policy_not_registered`，受限 token 只带收窄后的权限，WebSocket 撤销后回 401。

mod support;

use kxed::access::{Decision, Grants, Policy};
use kxed::identity::Identity;
use kxed::plugins::auth::RevokeScope;
use kxed::prelude::*;
use support::{app, check, sessions, token, Http, Post, PostPolicy};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_policy_decision_and_the_before_gate_reach_the_http_response() {
    let running = app().start().await.expect("start");
    let sessions = sessions(&running);
    let author = token(&sessions, "7", &["*"]).await;
    let stranger = token(&sessions, "8", &["*"]).await;
    let admin = token(&sessions, "9", &["*"]).await;
    let http = Http::new(&running);
    let (author, stranger, admin) = (
        Some(author.as_str()),
        Some(stranger.as_str()),
        Some(admin.as_str()),
    );

    assert_eq!(
        http.get("/posts/1/update", author).await,
        (200, "done".to_owned())
    );
    assert_eq!(
        http.code("/posts/1/update", stranger).await,
        (403, "forbidden".to_owned())
    );
    assert_eq!(
        http.code("/posts/2/view", author).await,
        (404, "not_found".to_owned())
    );
    // 隐藏的文章 2 与不存在的文章 3 响应逐字节相同，不泄漏文章存在与否。
    let hidden = http.raw("/posts/2/view", author).await;
    assert_eq!(hidden, http.raw("/posts/3/view", author).await);
    assert_eq!(
        hidden.2,
        br#"{"error":"not_found","message":"not found","status":404}"#
    );
    assert_eq!(
        http.code("/posts/1/export", author).await,
        (503, "authorization_unavailable".to_owned())
    );
    assert_eq!(
        http.code("/posts/1/update", None).await,
        (401, "unauthorized".to_owned())
    );

    // super-admin 由 before 规则先行放行，跳过具体资源的 Policy 检查。
    assert_eq!(http.get("/posts/1/update", admin).await.0, 200);
    assert_eq!(http.get("/posts/2/view", admin).await.0, 200);
    assert_eq!(http.get("/posts/1/export", admin).await.0, 200);

    assert_eq!(
        http.get("/can/1/update", author).await,
        (200, "true".to_owned())
    );
    assert_eq!(
        http.get("/can/1/update", stranger).await,
        (200, "false".to_owned())
    );
    assert_eq!(
        http.get("/can/2/view", author).await,
        (200, "false".to_owned())
    );
    assert_eq!(
        http.get("/can/1/update", None).await,
        (200, "false".to_owned())
    );

    // 漏登记属于装配错误，before 规则不会绕过该检查。
    for caller in [author, admin, None] {
        assert_eq!(
            http.code("/draft", caller).await,
            (500, "policy_not_registered".to_owned())
        );
    }
    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restricted_token_reaches_the_policy_with_its_narrowed_grants() {
    let running = app().start().await.expect("start");
    let sessions = sessions(&running);
    let author = token(&sessions, "7", &["posts.read"]).await;
    let admin = token(&sessions, "9", &["posts.read"]).await;
    let http = Http::new(&running);

    for restricted in [author.as_str(), admin.as_str()] {
        assert_eq!(
            http.code("/posts/1/update", Some(restricted)).await,
            (403, "forbidden".to_owned())
        );
        assert_eq!(http.get("/posts/1/view", Some(restricted)).await.0, 200);
        assert_eq!(http.get("/posts/2/view", Some(restricted)).await.0, 404);
    }
    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_revoked_token_fails_the_next_policy_check_on_an_upgraded_socket() {
    let running = app().start().await.expect("start");
    let sessions = sessions(&running);
    let author = token(&sessions, "7", &["*"]).await;
    let mut request = format!("ws://{}/editor", running.http_addr())
        .into_client_request()
        .unwrap();
    let bearer = format!("Bearer {author}");
    request
        .headers_mut()
        .insert("authorization", bearer.parse().unwrap());
    let (mut socket, _) = tokio_tungstenite::connect_async(request)
        .await
        .expect("WebSocket upgrade with the token");
    assert_eq!(check(&mut socket).await, "ok");

    assert_eq!(sessions.revoke("7", RevokeScope::All).await.unwrap(), 1);
    assert_eq!(check(&mut socket).await, "401");
    running.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn a_second_policy_for_the_same_resource_type_fails_start() {
    struct Lenient;

    impl Policy<Post> for Lenient {
        async fn check(&self, _: &Identity, _: &Grants, _: &str, _: &Post) -> Decision {
            Decision::Allow
        }
    }

    let started = App::new()
        .config(crate::ephemeral::config())
        .policy::<Post>(PostPolicy)
        .policy::<Post>(Lenient)
        .start()
        .await;
    let error = match started {
        Ok(running) => {
            running.shutdown().await.expect("shutdown");
            panic!("a second Policy for Post must fail start");
        }
        Err(error) => error.to_string(),
    };
    assert!(error.contains("App::policy::<"), "{error}");
    assert!(error.contains("Post>"), "{error}");
}
