use super::{test_spoke_sso, SPOKE_BIZ_ACTIONS};
use crate::auth::{EntityStore, MemoryEntityStore, StoredEdge, StoredEntity};
use crate::livecell::fly::sso_stateless::{now_unix, StatelessSsoClaims, StatelessSsoRuntime};
use crate::livecell::fly::tests::sso::{b64_key, send};
use crate::livecell::{fly_access_schema_fragment, FlyAccountPlugin, LivecellPlugin, Tenancy};
use axum::extract::ws::{Message as AxumWsMessage, Utf8Bytes, WebSocketUpgrade};
use axum::http::{header, HeaderValue, StatusCode};
use axum::routing::get;
use axum::Router;
use bytes::Bytes;
use futures_util::future::BoxFuture;
use futures_util::{SinkExt, StreamExt};
use kxed_core::audit::Actor;
use kxed_core::auth::{ActionSchema, EntityTypeSchema, EntityUid, SchemaFragment};
use kxed_core::testing::{PluginHarness, EVENT_LIMIT};
use kxed_core::{AppErr, ConnectionSink, GuardName, Reject, RequestContext, Uid, Ws};

const EXPIRY_WAIT: Duration = Duration::from_secs(3);

type WsHandler = Arc<dyn Fn(Ws) -> BoxFuture<'static, Result<(), AppErr>> + Send + Sync>;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;

struct LoopbackWsSink {
    request: RequestContext,
    tx: mpsc::UnboundedSender<AxumWsMessage>,
    terminated: AtomicBool,
}

impl ConnectionSink for LoopbackWsSink {
    fn request_context(&self) -> Option<&RequestContext> {
        Some(&self.request)
    }
    fn send_bytes(&self, bytes: Bytes) -> Result<(), Reject> {
        self.tx
            .send(AxumWsMessage::Binary(bytes))
            .map_err(|_| Reject::Closed)
    }
    fn send_text(&self, text: Utf8Bytes) -> Result<(), Reject> {
        self.tx
            .send(AxumWsMessage::Text(text))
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
        let _ = self.tx.send(AxumWsMessage::Close(None));
        Ok(())
    }
    fn terminate(&self) {
        self.terminated.store(true, Ordering::SeqCst);
        let _ = self.tx.send(AxumWsMessage::Close(None));
    }
    fn is_terminated(&self) -> bool {
        self.terminated.load(Ordering::SeqCst)
    }
}

fn ws_upgrade_router(handler_slot: Arc<OnceLock<WsHandler>>) -> Router {
    Router::new().route(
        "/_livecell",
        get(move |request: RequestContext, upgrade: WebSocketUpgrade| {
            let slot = handler_slot.clone();
            async move {
                let handler = slot.get().expect("ws handler installed").clone();
                upgrade.on_upgrade(move |socket| async move {
                    let (mut sender, receiver) = socket.split();
                    let (tx, mut rx) = mpsc::unbounded_channel();
                    let writer = tokio::spawn(async move {
                        while let Some(msg) = rx.recv().await {
                            let is_close = matches!(msg, AxumWsMessage::Close(_));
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

fn employee_schema() -> SchemaFragment {
    let mut fragment = SchemaFragment::new(None)
        .with_entity(EntityTypeSchema::new("Employee").with_member_of(["Group", "AppRole", "Role"]))
        .with_entity(EntityTypeSchema::new("Group").with_member_of(["AppRole"]))
        .with_entity(EntityTypeSchema::new("AppRole"));
    for meta in SPOKE_BIZ_ACTIONS {
        fragment = fragment.with_action(ActionSchema::from_meta(*meta));
    }
    fragment
}

const EMPLOYEE_POLICY: &str = r#"
permit(
    principal in AppRole::"gw_isobay:operator",
    action == Fly::Action::"Panel.Access",
    resource == Resource::"admin:/admin"
);
"#;

async fn seed_employee(store: &MemoryEntityStore) {
    let sys = Actor::system();
    let aping = EntityUid::new("Employee", "aping").unwrap();
    let ops = EntityUid::new("Group", "ops").unwrap();
    let role = EntityUid::new("AppRole", "gw_isobay:operator").unwrap();
    for uid in [&aping, &ops, &role] {
        store
            .upsert_entity(StoredEntity::new(uid.clone()), &sys, "ws seed")
            .await
            .unwrap();
    }
    store
        .grant_edge(StoredEdge::new(aping, ops.clone(), &sys, "g1"), &sys, "g1")
        .await
        .unwrap();
    store
        .grant_edge(StoredEdge::new(ops, role, &sys, "g2"), &sys, "g2")
        .await
        .unwrap();
}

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

    fn render(
        &self,
        _ctx: kxed_livecell::RenderCtx<'_>,
        sink: &mut kxed_livecell::RenderSink<'_>,
    ) {
        sink.buf.push_escaped(&format!("clicks:{}", self.clicks));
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
    ws: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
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
    seed_employee(&store).await;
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
        .with_schema_fragment(employee_schema())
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
        axum::serve(listener, router).await.unwrap();
    });

    let mut request = format!("ws://{addr}/_livecell")
        .into_client_request()
        .unwrap();
    request
        .headers_mut()
        .insert(header::COOKIE, HeaderValue::from_str(&cookie).unwrap());
    let (mut ws, response) = tokio_tungstenite::connect_async(request)
        .await
        .expect("websocket upgrade must succeed");
    assert_eq!(response.status(), StatusCode::SWITCHING_PROTOCOLS);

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

#[tokio::test]
async fn stateless_spoke_websocket_rejects_expired_identity_with_unauthorized_frame() {
    let store = Arc::new(MemoryEntityStore::new());
    seed_employee(&store).await;
    let sso = test_spoke_sso(98);
    let cookie = seal_cookie(&sso, "aping", 2);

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
        .with_schema_fragment(employee_schema())
        .with_schema_fragment(fly_access_schema_fragment())
        .with_policies(EMPLOYEE_POLICY)
        .with_principal_type("Employee");

    let ws_slot = Arc::new(OnceLock::new());
    let mut running = PluginHarness::new()
        .config_override("app.slug", "emp_livecell_ws_exp")
        .config_override("app.key", b64_key(98).as_str())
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
        axum::serve(listener, router).await.unwrap();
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
        "event_id": "connect-exp",
        "kind": "connect",
        "target": "connect",
    });
    ws.send(Message::Text(connect_payload.to_string().into()))
        .await
        .unwrap();
    let connected = next_json_frame(&mut ws).await;
    assert_eq!(connected["event_id"], "connect-exp", "{connected}");
    let rev = connected["revision"].as_u64().unwrap();

    tokio::time::sleep(EXPIRY_WAIT).await;
    let after_exp = serde_json::json!({
        "version": 1,
        "connection": connection,
        "page": page,
        "csrf": csrf,
        "guard": guard,
        "revision": rev,
        "event_id": "evt-ws-expired",
        "kind": "event",
        "target": "click",
        "calls": [{"method": "click", "params": []}],
    });
    ws.send(Message::Text(after_exp.to_string().into()))
        .await
        .unwrap();
    let rejected = next_json_frame(&mut ws).await;
    assert_eq!(rejected["event_id"], "evt-ws-expired", "{rejected}");
    assert_eq!(
        rejected["error"]["code"], "unauthorized",
        "expired stateless identity must return unauthorized frame: {rejected}"
    );

    server.abort();
    running.shutdown().await.unwrap();
}
