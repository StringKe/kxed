mod expiry_case;

use super::employee_principal_cases::{employee_authsync_schema, seed_employee_graph};
use super::test_spoke_sso;
use crate::auth::MemoryEntityStore;
use crate::livecell::fly::sso_stateless::{StatelessSsoClaims, StatelessSsoRuntime, now_unix};
use crate::livecell::fly::tests::sso::{b64_key, send};
use crate::livecell::{FlyAccountPlugin, LivecellPlugin, Tenancy, fly_access_schema_fragment};
use bytes::Bytes;
use futures_util::future::BoxFuture;
use futures_util::{SinkExt, StreamExt};
use kxed_core::http::extract::ConnectInfo;
use kxed_core::http::ws::{
    CloseFrame, Utf8Bytes, WebSocket, WsError, WsMessage, WsUpgrade, WsUpgradeDriver,
};
use kxed_core::http::{
    Body, HeaderValue, Method, Request, Router, StatusCode, get, header, to_bytes,
};
use kxed_core::testing::{EVENT_LIMIT, PluginHarness};
use kxed_core::{AppErr, ConnectionSink, GuardName, Reject, RequestContext, Uid, Ws};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot, watch};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::protocol::{
    CloseFrame as TungsteniteCloseFrame, Role, WebSocketConfig,
};
use tokio_tungstenite::tungstenite::{Error as TungsteniteError, Message};

type WsHandler = Arc<dyn Fn(Ws) -> BoxFuture<'static, Result<(), AppErr>> + Send + Sync>;

struct LoopbackWsSink {
    request: RequestContext,
    tx: mpsc::UnboundedSender<WsMessage>,
    terminated: AtomicBool,
}

impl ConnectionSink for LoopbackWsSink {
    fn request_context(&self) -> Option<&RequestContext> {
        Some(&self.request)
    }
    fn send_bytes(&self, bytes: Bytes) -> Result<(), Reject> {
        self.tx
            .send(WsMessage::Binary(bytes))
            .map_err(|_| Reject::Closed)
    }
    fn send_text(&self, text: Utf8Bytes) -> Result<(), Reject> {
        self.tx
            .send(WsMessage::Text(text))
            .map_err(|_| Reject::Closed)
    }
    fn send_text_wait(&self, text: Utf8Bytes) -> BoxFuture<'_, Result<(), Reject>> {
        let res = self.send_text(text);
        Box::pin(async move { res })
    }
    fn bind(&self, _: Uid) -> Result<(), Reject> {
        Ok(())
    }
    fn unbind(&self) -> Result<(), Reject> {
        Ok(())
    }
    fn join(&self, _: &str) -> Result<(), Reject> {
        Ok(())
    }
    fn leave(&self, _: &str) -> Result<(), Reject> {
        Ok(())
    }
    fn close(&self) -> Result<(), Reject> {
        let _ = self.tx.send(WsMessage::Close(None));
        Ok(())
    }
    fn terminate(&self) {
        self.terminated.store(true, Ordering::SeqCst);
        let _ = self.tx.send(WsMessage::Close(None));
    }
    fn is_terminated(&self) -> bool {
        self.terminated.load(Ordering::SeqCst)
    }
}

fn ws_upgrade_router(handler_slot: Arc<OnceLock<WsHandler>>) -> Router {
    Router::new().route(
        "/_livecell",
        get(move |request: RequestContext, upgrade: WsUpgrade| {
            let slot = handler_slot.clone();
            async move {
                let handler = slot.get().expect("ws handler installed").clone();
                upgrade.on_upgrade(move |socket| async move {
                    let (mut sender, receiver) = socket.split();
                    let (tx, mut rx) = mpsc::unbounded_channel();
                    let writer = tokio::spawn(async move {
                        while let Some(msg) = rx.recv().await {
                            let is_close = matches!(msg, WsMessage::Close(_));
                            if sender.send(msg).await.is_err() || is_close {
                                break;
                            }
                        }
                    });
                    let sink = Arc::new(LoopbackWsSink {
                        request,
                        tx,
                        terminated: AtomicBool::new(false),
                    });
                    let (_shutdown_tx, shutdown_rx) = watch::channel(false);
                    let ws = Ws::new(receiver, sink.clone(), shutdown_rx);
                    let _ = handler(ws).await;
                    let _ = sink.close();
                    let _ = writer.await;
                })
            }
        }),
    )
}

fn to_tungstenite(msg: WsMessage) -> Message {
    match msg {
        WsMessage::Text(text) => Message::Text(text.as_str().to_owned().into()),
        WsMessage::Binary(bytes) => Message::Binary(bytes),
        WsMessage::Ping(bytes) => Message::Ping(bytes),
        WsMessage::Pong(bytes) => Message::Pong(bytes),
        WsMessage::Close(frame) => Message::Close(frame.map(|f| TungsteniteCloseFrame {
            code: f.code.into(),
            reason: f.reason.as_str().to_owned().into(),
        })),
    }
}

fn from_tungstenite(msg: Message) -> Option<WsMessage> {
    match msg {
        Message::Text(text) => Some(WsMessage::Text(Utf8Bytes::from(text.as_str().to_owned()))),
        Message::Binary(bytes) => Some(WsMessage::Binary(bytes)),
        Message::Ping(bytes) => Some(WsMessage::Ping(bytes)),
        Message::Pong(bytes) => Some(WsMessage::Pong(bytes)),
        Message::Close(frame) => Some(WsMessage::Close(frame.map(|f| CloseFrame {
            code: u16::from(f.code),
            reason: Utf8Bytes::from(f.reason.as_str().to_owned()),
        }))),
        Message::Frame(_) => None,
    }
}

fn map_ws_error(err: TungsteniteError) -> WsError {
    match err {
        TungsteniteError::ConnectionClosed | TungsteniteError::AlreadyClosed => WsError::Closed,
        other => WsError::Other(other.to_string()),
    }
}

async fn serve_ws_router(listener: TcpListener, router: Router) {
    let service = router.into_service();
    while let Ok((mut stream, peer)) = listener.accept().await {
        let service = service.clone();
        tokio::spawn(async move {
            let (mut buf, mut tmp) = (Vec::with_capacity(4096), [0u8; 4096]);
            let end = loop {
                if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    break p;
                }
                let Ok(n) = stream.read(&mut tmp).await else {
                    return;
                };
                if n == 0 {
                    return;
                }
                buf.extend_from_slice(&tmp[..n]);
            };
            let Ok(head) = std::str::from_utf8(&buf[..end]) else {
                return;
            };
            let mut lines = head.split("\r\n");
            let mut parts = lines.next().unwrap_or("").split_whitespace();
            let (Some(m), Some(target)) = (parts.next(), parts.next()) else {
                return;
            };
            let Ok(method) = Method::from_bytes(m.as_bytes()) else {
                return;
            };
            let mut builder = Request::builder().method(method).uri(target);
            for (k, v) in lines.filter_map(|l| l.split_once(':')) {
                builder = builder.header(k.trim(), v.trim());
            }
            let Ok(mut req) = builder.body(Body::empty()) else {
                return;
            };
            req.extensions_mut().insert(ConnectInfo(peer));
            let (upgrade_tx, upgrade_rx) = oneshot::channel::<TcpStream>();
            req.extensions_mut()
                .insert(WsUpgradeDriver::new(move |config, callback| {
                    tokio::spawn(async move {
                        let Ok(upgraded) = upgrade_rx.await else {
                            return;
                        };
                        let ws_config = WebSocketConfig::default()
                            .max_message_size(Some(config.max_message_size))
                            .max_frame_size(Some(config.max_frame_size));
                        let ws = WebSocketStream::from_raw_socket(
                            upgraded,
                            Role::Server,
                            Some(ws_config),
                        )
                        .await;
                        let (sink, stream) = ws.split();
                        let mapped_sink = sink.sink_map_err(map_ws_error).with(|msg: WsMessage| {
                            std::future::ready(Ok::<_, WsError>(to_tungstenite(msg)))
                        });
                        let mapped_stream = stream.filter_map(|item| async move {
                            match item {
                                Ok(msg) => from_tungstenite(msg).map(Ok),
                                Err(err) => Some(Err(map_ws_error(err))),
                            }
                        });
                        callback(WebSocket::new(
                            Box::pin(mapped_sink),
                            Box::pin(mapped_stream),
                            config.selected_protocol,
                        ))
                        .await;
                    });
                }));

            let res = service.call(req).await;
            let status = res.status();
            let mut out = format!(
                "HTTP/1.1 {} {}\r\n",
                status.as_u16(),
                status.canonical_reason().unwrap_or("")
            )
            .into_bytes();
            if status == StatusCode::SWITCHING_PROTOCOLS {
                for (k, v) in res.headers() {
                    out.extend_from_slice(format!("{}: ", k.as_str()).as_bytes());
                    out.extend_from_slice(v.as_bytes());
                    out.extend_from_slice(b"\r\n");
                }
                out.extend_from_slice(b"\r\n");
                if stream.write_all(&out).await.is_ok() && stream.flush().await.is_ok() {
                    let _ = upgrade_tx.send(stream);
                }
                return;
            }
            let headers = res.headers().clone();
            let body_bytes = to_bytes(res.into_body(), usize::MAX)
                .await
                .unwrap_or_default();
            for (k, v) in &headers {
                if k == header::TRANSFER_ENCODING || k == header::CONNECTION {
                    continue;
                }
                out.extend_from_slice(format!("{}: ", k.as_str()).as_bytes());
                out.extend_from_slice(v.as_bytes());
                out.extend_from_slice(b"\r\n");
            }
            out.extend_from_slice(
                format!(
                    "content-length: {}\r\nconnection: close\r\n\r\n",
                    body_bytes.len()
                )
                .as_bytes(),
            );
            out.extend_from_slice(&body_bytes);
            let _ = stream.write_all(&out).await;
            let _ = stream.shutdown().await;
        });
    }
}

const EMPLOYEE_POLICY: &str = r#"
permit(
    principal in AppRole::"gw_isobay:operator",
    action == Fly::Action::"Panel.Access",
    resource == Resource::"admin:/admin"
);
"#;

struct WsSpokePage {
    clicks: u32,
}

impl kxed_livecell::LiveComponent for WsSpokePage {
    async fn event(
        &mut self,
        _event: kxed_livecell::ComponentEvent,
        _ctx: &mut kxed_livecell::EventCtx<'_>,
    ) -> kxed_livecell::LiveResult {
        self.clicks += 1;
        Ok(())
    }

    fn render(&self, _ctx: kxed_livecell::RenderCtx<'_>) -> impl kxed_livecell::RenderSsr {
        format!("clicks:{}", self.clicks)
    }
}

fn seal_cookie(sso: &crate::livecell::FlySsoConfig, user_id: &str, ttl_secs: i64) -> String {
    let rt = StatelessSsoRuntime::from_config(
        sso,
        GuardName::new("user").unwrap(),
        false,
        Duration::from_secs(3600),
    )
    .unwrap();
    let now = now_unix().unwrap();
    let claims = StatelessSsoClaims::new(user_id, now, now + ttl_secs).with_tenant("default");
    format!("kxed_sso={}", rt.seal(&claims).unwrap())
}

fn attr(html: &str, name: &str) -> String {
    let needle = format!("{name}=\"");
    let start = html
        .find(&needle)
        .unwrap_or_else(|| panic!("missing {name} in {html}"))
        + needle.len();
    html[start..].split('"').next().unwrap().to_owned()
}

async fn next_json_frame(
    ws: &mut WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
) -> serde_json::Value {
    let item = tokio::time::timeout(EVENT_LIMIT, ws.next())
        .await
        .expect("timed out waiting for websocket frame");
    match item {
        Some(Ok(Message::Text(text))) => serde_json::from_str(&text).unwrap(),
        other => panic!("expected text JSON frame, got {other:?}"),
    }
}

#[tokio::test]
async fn stateless_spoke_employee_websocket_stays_online_and_closes_unauthorized_on_revocation() {
    let store = Arc::new(MemoryEntityStore::new());
    seed_employee_graph(&store, "Employee").await;
    let revoked = Arc::new(AtomicBool::new(false));
    let revoked_flag = revoked.clone();
    let sso = test_spoke_sso(97).with_revocation_check(move |_claims| {
        let flag = revoked_flag.clone();
        async move { flag.load(Ordering::SeqCst) }
    });
    let cookie = seal_cookie(&sso, "aping", 3600);

    let livecell = LivecellPlugin::new();
    livecell
        .runtime()
        .page("/admin", || WsSpokePage { clicks: 0 })
        .unwrap();
    let fly = FlyAccountPlugin::stateless_spoke("/account", "/admin")
        .unwrap()
        .with_tenancy(Tenancy::Single)
        .with_sso(sso)
        .with_entity_store(store)
        .with_schema_fragment(employee_authsync_schema("Employee"))
        .with_schema_fragment(fly_access_schema_fragment())
        .with_policies(EMPLOYEE_POLICY)
        .with_principal_type("Employee");

    let ws_slot = Arc::new(OnceLock::new());
    let mut running = PluginHarness::new()
        .config_override("app.slug", "emp_livecell_ws")
        .config_override("app.key", b64_key(97).as_str())
        .config_override("session.cookie.secure", false)
        .plugin(livecell)
        .plugin(fly)
        .boot_http(ws_upgrade_router(ws_slot.clone()), Some(Router::new()))
        .await
        .unwrap();
    let livecell_ws = running
        .ws_routes()
        .iter()
        .find(|route| route.path == "/_livecell")
        .expect("livecell ws route registered")
        .handler
        .clone();
    let _ = ws_slot.set(livecell_ws);
    let router = running.http().unwrap();

    let (status, _, _, html) = send(
        &router,
        "GET",
        "/admin",
        Some(cookie.as_str()),
        &[],
        String::new(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "GET /admin failed: {html}");

    let connection = attr(&html, "data-livecell-connection");
    let page = attr(&html, "data-livecell-page");
    let csrf = attr(&html, "data-livecell-csrf");
    let guard = attr(&html, "data-livecell-guard");

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        serve_ws_router(listener, router).await;
    });

    let mut request = format!("ws://{addr}/_livecell")
        .into_client_request()
        .unwrap();
    request
        .headers_mut()
        .insert(header::COOKIE, HeaderValue::from_str(&cookie).unwrap());
    let (mut ws, _) = tokio_tungstenite::connect_async(request).await.unwrap();

    let connect_payload = serde_json::json!({
        "version": 1,
        "connection": connection,
        "page": page,
        "csrf": csrf,
        "guard": guard,
        "revision": 0,
        "event_id": "connect-1",
        "kind": "connect",
        "target": "connect",
    });
    ws.send(Message::Text(connect_payload.to_string().into()))
        .await
        .unwrap();
    let connected = next_json_frame(&mut ws).await;
    assert_eq!(connected["event_id"], "connect-1", "{connected}");
    assert!(connected["error"].is_null(), "{connected}");
    let rev = connected["revision"].as_u64().unwrap();

    let event_payload = serde_json::json!({
        "version": 1,
        "connection": connection,
        "page": page,
        "csrf": csrf,
        "guard": guard,
        "revision": rev,
        "event_id": "evt-ws-1",
        "kind": "event",
        "target": "click",
        "calls": [{"method": "click", "params": []}],
    });
    ws.send(Message::Text(event_payload.to_string().into()))
        .await
        .unwrap();
    let updated = next_json_frame(&mut ws).await;
    assert_eq!(updated["event_id"], "evt-ws-1", "{updated}");
    assert!(updated["error"].is_null(), "{updated}");
    let rev = updated["revision"].as_u64().unwrap();

    revoked.store(true, Ordering::SeqCst);
    let after_revoke = serde_json::json!({
        "version": 1,
        "connection": connection,
        "page": page,
        "csrf": csrf,
        "guard": guard,
        "revision": rev,
        "event_id": "evt-ws-revoked",
        "kind": "event",
        "target": "click",
        "calls": [{"method": "click", "params": []}],
    });
    ws.send(Message::Text(after_revoke.to_string().into()))
        .await
        .unwrap();
    let rejected = next_json_frame(&mut ws).await;
    assert_eq!(rejected["event_id"], "evt-ws-revoked", "{rejected}");
    assert_eq!(
        rejected["error"]["code"], "unauthorized",
        "revoked stateless identity must return unauthorized frame, not silent 503 drop: {rejected}"
    );
    let closed = tokio::time::timeout(EVENT_LIMIT, ws.next())
        .await
        .expect("socket should close after unauthorized frame");
    assert!(
        matches!(closed, None | Some(Ok(Message::Close(_))) | Some(Err(_))),
        "expected socket close after unauthorized frame, got {closed:?}"
    );

    server.abort();
    running.shutdown().await.unwrap();
}
