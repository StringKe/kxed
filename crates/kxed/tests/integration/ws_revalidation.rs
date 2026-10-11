//! 普通 WebSocket 上的 `require_role` 每次都按认证记录复查：经真实 HTTP 升级的 token 连接，撤销之后的下一帧回 401。

use futures_util::{SinkExt, StreamExt};
use kxed::access::{AccessError, Grants, GuardAccess};
use kxed::identity::Identity;
use kxed::plugins::auth::{
    AuthError, AuthGuards, AuthPlugin, AuthPrincipal, AuthSessionValidator, LoginOptions,
    MemoryAuthStore, RevokeScope, StoredAuthSession,
};
use kxed::prelude::*;
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Message};

struct Active;

impl AuthSessionValidator for Active {
    async fn valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
        Ok(true)
    }
}

struct Operators;

impl GuardAccess for Operators {
    async fn grants(&self, _: &Identity) -> Result<Grants, AccessError> {
        Ok(Grants::roles_only(["operator"])?)
    }
}

/// 每收一帧检查一次角色并回写结果：放行回 `ok`，拒绝回状态码。
async fn guarded(mut socket: Ws) -> Result<(), AppErr> {
    while socket.recv().await?.is_some() {
        let reply = match socket.require_role("operator").await {
            Ok(()) => "ok".to_owned(),
            Err(error) => error.status().as_u16().to_string(),
        };
        socket.send_text_wait(reply).await?;
    }
    Ok(())
}

async fn check(
    socket: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
) -> String {
    socket.send(Message::Text("check".into())).await.unwrap();
    let reply = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, socket.next())
        .await
        .expect("WebSocket reply in time")
        .expect("WebSocket frame")
        .expect("WebSocket read");
    reply.to_text().unwrap().to_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_revoked_token_fails_the_next_role_check_on_an_upgraded_socket() {
    let auth = AuthPlugin::new()
        .with_store(MemoryAuthStore::new(16).unwrap(), Active)
        .with_access(Operators);
    let running = App::new()
        .config(crate::ephemeral::config())
        .plugin(auth)
        .routes(|router| {
            router.ws("/socket", guarded);
        })
        .start()
        .await
        .expect("start");
    let guards = running.require_state::<AuthGuards>().unwrap();
    let sessions = guards.get("user").expect("default guard").clone();
    // 空 abilities 的 token 没有任何角色，`*` 才取到 `Operators` 给出的全部 grants。
    let options = LoginOptions {
        abilities: vec!["*".to_owned()],
        ..LoginOptions::default()
    };
    let issued = sessions
        .issue_token(AuthPrincipal::new("7"), options)
        .await
        .unwrap();

    let mut request = format!("ws://{}/socket", running.http)
        .into_client_request()
        .unwrap();
    let bearer = format!("Bearer {}", issued.token.expose_secret());
    request
        .headers_mut()
        .insert("authorization", bearer.parse().unwrap());
    let (mut socket, _) = tokio_tungstenite::connect_async(request)
        .await
        .expect("WebSocket upgrade with the token");
    assert_eq!(check(&mut socket).await, "ok");
    assert_eq!(check(&mut socket).await, "ok");

    let revoked = sessions.revoke("7", RevokeScope::All).await.unwrap();
    assert_eq!(revoked, 1);
    assert_eq!(check(&mut socket).await, "401");
    running.shutdown().await.expect("shutdown");
}
