//! 带身份的 SSE 流在发出事件前按认证记录复查：撤销之后流以一帧 `kxed.unauthorized` 结束。

use kxed::http::sse::{Sse, UNAUTHORIZED_EVENT};
use kxed::plugins::auth::{
    AuthError, AuthGuards, AuthPlugin, AuthPrincipal, AuthSessionValidator, LoginOptions,
    MemoryAuthStore, RevokeScope, StoredAuthSession,
};
use kxed::prelude::*;
use kxed_core::testing::EVENT_LIMIT;
use std::time::Duration;

/// 广播之间等待读到数据的时长；短于复查间隔，撤销后的事件持续触发下一次复查。
const READ_SLICE: Duration = Duration::from_millis(100);

#[event]
pub struct Bulletin {
    pub title: String,
}

struct Active;

impl AuthSessionValidator for Active {
    async fn is_valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
        Ok(true)
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_revoked_token_ends_the_topic_stream_with_an_unauthorized_frame() {
    let running = App::new()
        .config(crate::ephemeral::config())
        .plugin(AuthPlugin::new().with_store(MemoryAuthStore::new(16).unwrap(), Active))
        .channel("bulletins", |_, _| async { Ok(true) })
        .routes(|router| {
            router.get("/bulletins", |ctx: AppCtx| async move {
                Sse::from_topic(&ctx, "bulletins").await
            });
        })
        .start()
        .await
        .expect("start");
    let guards = running.require_state::<AuthGuards>().unwrap();
    let sessions = guards.get("user").expect("default guard").clone();
    let issued = sessions
        .issue_token(AuthPrincipal::new("7"), LoginOptions::default())
        .await
        .unwrap();
    let mut response = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client")
        .get(format!("http://{}/bulletins", running.http_addr()))
        .bearer_auth(issued.token.expose_secret())
        .send()
        .await
        .expect("connect");
    assert_eq!(response.status(), 200);

    let mut revoked = false;
    let text = tokio::time::timeout(EVENT_LIMIT, async {
        let mut text = String::new();
        loop {
            let _ = running
                .app()
                .broadcast(
                    "bulletins",
                    Bulletin {
                        title: "news".into(),
                    },
                )
                .await;
            if let Ok(chunk) = tokio::time::timeout(READ_SLICE, response.chunk()).await {
                match chunk.expect("read chunk") {
                    Some(chunk) => text.push_str(&String::from_utf8_lossy(&chunk)),
                    None => return text,
                }
            }
            if !revoked && text.contains("news") {
                assert!(!text.contains(UNAUTHORIZED_EVENT), "{text}");
                sessions.revoke("7", RevokeScope::All).await.unwrap();
                revoked = true;
            }
        }
    })
    .await
    .expect("the stream ends after the token is revoked");
    assert!(revoked, "{text}");
    assert!(
        text.contains(&format!("event: {UNAUTHORIZED_EVENT}\n")),
        "{text}"
    );
    running.shutdown().await.expect("shutdown");
}

/// 推送由服务端发起：只有事件在流动的连接不续期，闲置期限到了流照样以 `kxed.unauthorized` 结束。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn server_pushed_events_do_not_extend_the_idle_deadline() {
    let running = App::new()
        .config(crate::ephemeral::config())
        .plugin(AuthPlugin::new().with_store(MemoryAuthStore::new(16).unwrap(), Active))
        .channel("bulletins", |_, _| async { Ok(true) })
        .routes(|router| {
            router.get("/bulletins", |ctx: AppCtx| async move {
                Sse::from_topic(&ctx, "bulletins").await
            });
        })
        .start()
        .await
        .expect("start");
    let guards = running.require_state::<AuthGuards>().unwrap();
    let sessions = guards.get("user").expect("default guard").clone();
    let options = LoginOptions {
        idle_seconds: Some(2),
        ..LoginOptions::default()
    };
    let issued = sessions
        .issue_token(AuthPrincipal::new("7"), options)
        .await
        .unwrap();
    let mut response = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client")
        .get(format!("http://{}/bulletins", running.http_addr()))
        .bearer_auth(issued.token.expose_secret())
        .send()
        .await
        .expect("connect");
    assert_eq!(response.status(), 200);

    let text = tokio::time::timeout(EVENT_LIMIT, async {
        let mut text = String::new();
        loop {
            let _ = running
                .app()
                .broadcast(
                    "bulletins",
                    Bulletin {
                        title: "news".into(),
                    },
                )
                .await;
            if let Ok(chunk) = tokio::time::timeout(READ_SLICE, response.chunk()).await {
                match chunk.expect("read chunk") {
                    Some(chunk) => text.push_str(&String::from_utf8_lossy(&chunk)),
                    None => return text,
                }
            }
        }
    })
    .await
    .expect("the stream ends once the idle deadline passes");
    assert!(text.contains("news"), "{text}");
    assert!(
        text.contains(&format!("event: {UNAUTHORIZED_EVENT}\n")),
        "{text}"
    );
    running.shutdown().await.expect("shutdown");
}
