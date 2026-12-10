//! 普通 WebSocket 上的 `require_role` 缺省每次都按认证记录复查：经真实 HTTP 升级的 token 连接，撤销之后的下一帧回 401；
//! `Ws::revalidate_every` 定了间隔的连接在间隔内不读认证存储，撤销在间隔过后的第一次检查生效。

use futures_util::{SinkExt, StreamExt};
use kxed::auth::{
    ActionMeta, ActionSet, Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture,
    DenyReason, FilterPlan, FilterRequest,
};
use kxed::net::{Ws, WsFrame};
use kxed::plugins::auth::{
    AuthError, AuthGuards, AuthPlugin, AuthPrincipal, AuthSessionValidator, LoginOptions,
    MemoryAuthStore, RevokeScope, StoredAuthSession,
};
use kxed::prelude::*;
use kxed_core::testing::{EVENT_LIMIT, UNTESTED_LEASE};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Message};

type Client =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

struct Active;

impl AuthSessionValidator for Active {
    async fn is_valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
        Ok(true)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OpsAction {
    Operator,
}

impl ActionSet for OpsAction {
    const NAMESPACE: &'static str = "Ops";

    fn action_meta(self) -> ActionMeta {
        ActionMeta {
            id: "ops.operator",
            namespace: Self::NAMESPACE,
            name: "Operator",
            resource_type: None,
            read: true,
            write: false,
            sensitive: false,
        }
    }

    fn all_actions() -> &'static [ActionMeta] {
        &[ActionMeta {
            id: "ops.operator",
            namespace: Self::NAMESPACE,
            name: "Operator",
            resource_type: None,
            read: true,
            write: false,
            sensitive: false,
        }]
    }
}

struct OperatorsAuthorizer;

impl Authorizer for OperatorsAuthorizer {
    fn inspect<'a>(
        &'a self,
        request: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        Box::pin(async move {
            if request.action == "ops.operator" {
                Ok(AuthzDecision::allow(vec!["operator".to_owned()], 0))
            } else {
                Ok(AuthzDecision::deny(
                    Vec::new(),
                    DenyReason::NoMatchingPermit,
                    0,
                ))
            }
        })
    }

    fn plan_filter<'a>(
        &'a self,
        _request: &'a FilterRequest,
    ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
        Box::pin(async move { Ok(FilterPlan::AllowAll) })
    }
}

/// 每收一帧检查一次角色并回写结果：放行回 `ok`，拒绝回状态码。
async fn guarded(mut socket: Ws) -> Result<(), AppErr> {
    while socket.recv().await?.is_some() {
        let reply = match socket
            .ctx()
            .auth()
            .authorize_action(OpsAction::Operator)
            .await
        {
            Ok(_) => "ok".to_owned(),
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
        .with_authorizer(Arc::new(OperatorsAuthorizer));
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

/// 复查一次认证记录就计一次数：间隔内的检查读不读认证存储由它见证。
struct Counted(Arc<AtomicUsize>);

impl AuthSessionValidator for Counted {
    async fn is_valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(true)
    }
}

/// `every:<毫秒>` 帧给这条连接定复查间隔，其余帧检查一次角色。
async fn paced(mut socket: Ws) -> Result<(), AppErr> {
    while let Some(frame) = socket.recv().await? {
        let WsFrame::Text(text) = frame else {
            return Err(AppErr::bad_request("text frames only"));
        };
        let reply = match text.as_str().strip_prefix("every:") {
            Some(millis) => {
                let millis = millis
                    .parse()
                    .map_err(|_| AppErr::bad_request("every:<milliseconds>"))?;
                socket.revalidate_every(Duration::from_millis(millis));
                "paced".to_owned()
            }
            None => match socket
                .ctx()
                .auth()
                .authorize_action(OpsAction::Operator)
                .await
            {
                Ok(_) => "ok".to_owned(),
                Err(error) => error.status().as_u16().to_string(),
            },
        };
        socket.send_text_wait(reply).await?;
    }
    Ok(())
}

async fn say(socket: &mut Client, text: String) -> String {
    socket.send(Message::Text(text.into())).await.unwrap();
    let reply = tokio::time::timeout(EVENT_LIMIT, socket.next())
        .await
        .expect("WebSocket reply in time")
        .expect("WebSocket frame")
        .expect("WebSocket read");
    reply.to_text().unwrap().to_owned()
}

/// 定了间隔的真实连接：间隔内的检查不读认证存储，撤销也不生效；间隔一过，下一次检查按认证记录回 401。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_paced_socket_skips_the_auth_store_until_its_interval_ends() {
    let checks = Arc::new(AtomicUsize::new(0));
    let auth = AuthPlugin::new()
        .with_store(MemoryAuthStore::new(16).unwrap(), Counted(checks.clone()))
        .with_authorizer(Arc::new(OperatorsAuthorizer));
    let running = App::new()
        .config(crate::ephemeral::config())
        .plugin(auth)
        .routes(|router| {
            router.ws("/socket", paced);
        })
        .start()
        .await
        .expect("start");
    let guards = running.require_state::<AuthGuards>().unwrap();
    let sessions = guards.get("user").expect("default guard").clone();
    let options = LoginOptions {
        abilities: vec!["*".to_owned()],
        ..LoginOptions::default()
    };
    let issued = sessions
        .issue_token(AuthPrincipal::new("9"), options)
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

    // 缺省每次检查都复查：计数随检查增加，证明它接在复查路径上。
    let upgraded = checks.load(Ordering::SeqCst);
    assert_eq!(say(&mut socket, "check".to_owned()).await, "ok");
    let unpaced = checks.load(Ordering::SeqCst);
    assert!(unpaced > upgraded, "{upgraded} -> {unpaced}");

    // 间隔取被测范围之外的 1 小时：第一次检查复查并记下时刻，此后的检查与撤销都落在间隔内。
    let hour = format!("every:{}", UNTESTED_LEASE.as_millis());
    assert_eq!(say(&mut socket, hour).await, "paced");
    assert_eq!(say(&mut socket, "check".to_owned()).await, "ok");
    let paced = checks.load(Ordering::SeqCst);
    assert!(paced > unpaced, "{unpaced} -> {paced}");
    assert_eq!(sessions.revoke("9", RevokeScope::All).await.unwrap(), 1);
    for _ in 0..3 {
        assert_eq!(say(&mut socket, "check".to_owned()).await, "ok");
    }
    assert_eq!(
        checks.load(Ordering::SeqCst),
        paced,
        "no read inside the interval"
    );

    // 切换为 1ms 复查间隔：缓存结果到期后下一次检查即读到撤销状态并返回 401。
    assert_eq!(say(&mut socket, "every:1".to_owned()).await, "paced");
    let refused = tokio::time::timeout(EVENT_LIMIT, async {
        while say(&mut socket, "check".to_owned()).await != "401" {}
    });
    refused
        .await
        .expect("the revocation takes effect once the interval has passed");
    running.shutdown().await.expect("shutdown");
}

/// 按认证身份绑定 uid 后只回显、从不复查身份：撤销之后只有强制断开能关掉它。
async fn unchecked(mut socket: Ws) -> Result<(), AppErr> {
    let uid = socket.identity().ok_or_else(AppErr::unauthorized)?.uid();
    socket.bind(uid)?;
    while let Some(WsFrame::Text(text)) = socket.recv().await? {
        socket.send_text_wait(text).await?;
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn revoking_every_record_closes_a_socket_that_never_rechecks() {
    let auth = AuthPlugin::new().with_store(MemoryAuthStore::new(16).unwrap(), Active);
    let running = App::new()
        .config(crate::ephemeral::config())
        .plugin(auth)
        .routes(|router| {
            router.ws("/socket", unchecked);
        })
        .start()
        .await
        .expect("start");
    let guards = running.require_state::<AuthGuards>().unwrap();
    let sessions = guards.get("user").expect("default guard").clone();
    let issued = sessions
        .issue_token(AuthPrincipal::new("11"), LoginOptions::default())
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
    assert_eq!(say(&mut socket, "echo".to_owned()).await, "echo");

    assert_eq!(sessions.revoke("11", RevokeScope::All).await.unwrap(), 1);
    let closed = tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            match socket.next().await {
                Some(Ok(Message::Close(frame))) => return frame,
                Some(Ok(_)) => continue,
                other => panic!("expected a close frame, got {other:?}"),
            }
        }
    });
    let frame = closed.await.expect("closed in time").expect("close frame");
    assert_eq!(u16::from(frame.code), 4001);
    running.shutdown().await.expect("shutdown");
}
