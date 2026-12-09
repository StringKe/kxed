//! 经真实 App 与 `AuthPlugin` 的统一 Cedar `Authorizer` 判定：handler 里 `ctx.auth().authorize` 与 `ctx.auth().inspect` 按决策返回对应状态码，受限 token 透传收窄后的 abilities，WebSocket 撤销后回 401。

mod support;

use kxed::plugins::auth::RevokeScope;
use kxed::prelude::*;
use support::{app, check, sessions, token, Http};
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
        (403, "forbidden".to_owned())
    );
    assert_eq!(
        http.code("/posts/3/view", author).await,
        (404, "not_found".to_owned())
    );
    assert_eq!(
        http.code("/posts/1/export", author).await,
        (503, "authorization_unavailable".to_owned())
    );
    assert_eq!(
        http.code("/posts/1/update", None).await,
        (401, "unauthorized".to_owned())
    );

    // super-admin 无受限 token 时全局放行。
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
        assert_eq!(http.get("/posts/2/view", Some(restricted)).await.0, 403);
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
