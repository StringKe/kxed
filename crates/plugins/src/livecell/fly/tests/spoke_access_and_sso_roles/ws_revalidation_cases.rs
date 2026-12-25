use super::employee_principal_cases::{employee_authsync_schema, seed_employee_graph};
use super::test_spoke_sso;
use crate::auth::MemoryEntityStore;
use crate::livecell::fly::sso_stateless::{StatelessSsoClaims, StatelessSsoRuntime, now_unix};
use crate::livecell::fly::tests::sso::{b64_key, send};
use crate::livecell::{FlyAccountPlugin, LivecellPlugin, Tenancy, fly_access_schema_fragment};
use bytes::Bytes;
use futures_util::future::BoxFuture;
use kxed_core::http::ws::{Utf8Bytes, WsError, WsMessage};
use kxed_core::http::{Body, Request, Router, StatusCode, get, header};
use kxed_core::testing::{EVENT_LIMIT, PluginHarness};
use kxed_core::{ConnectionSink, GuardName, Reject, RequestContext, Uid, Ws};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, watch};

const EXPIRY_WAIT: Duration = Duration::from_secs(3);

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

fn ws_ctx_capture_router(captured: Arc<Mutex<Option<RequestContext>>>) -> Router {
    Router::new().route(
        "/_livecell_ws_ctx",
        get(move |request: RequestContext| {
            let captured = captured.clone();
            async move {
                *captured.lock().unwrap() = Some(request);
                StatusCode::OK
            }
        }),
    )
}

async fn capture_ws_request_context(
    router: &Router,
    captured: &Arc<Mutex<Option<RequestContext>>>,
    cookie: &str,
) -> RequestContext {
    let req = Request::get("/_livecell_ws_ctx")
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap();
    let res = router.call_oneshot(req).await;
    assert_eq!(res.status(), StatusCode::OK);
    captured
        .lock()
        .unwrap()
        .take()
        .expect("ws RequestContext captured")
}

fn spawn_loopback_ws(
    request: RequestContext,
    handler: kxed_core::WsHandlerFn,
) -> (
    mpsc::UnboundedSender<WsMessage>,
    mpsc::UnboundedReceiver<WsMessage>,
    tokio::task::JoinHandle<()>,
) {
    let (in_tx, in_rx) = mpsc::unbounded_channel::<WsMessage>();
    let (out_tx, out_rx) = mpsc::unbounded_channel::<WsMessage>();
    let sink = Arc::new(LoopbackWsSink {
        request,
        tx: out_tx,
        terminated: AtomicBool::new(false),
    });
    let inbound = futures_util::stream::unfold(in_rx, |mut rx| async move {
        rx.recv()
            .await
            .map(|msg| (Ok::<WsMessage, WsError>(msg), rx))
    });
    let task = tokio::spawn(async move {
        let (_shutdown_tx, shutdown_rx) = watch::channel(false);
        let ws = Ws::new(inbound, sink.clone(), shutdown_rx);
        let _ = handler(ws).await;
        let _ = sink.close();
    });
    (in_tx, out_rx, task)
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

async fn next_json_frame(rx: &mut mpsc::UnboundedReceiver<WsMessage>) -> serde_json::Value {
    let item = tokio::time::timeout(EVENT_LIMIT, rx.recv())
        .await
        .expect("timed out waiting for websocket frame");
    match item {
        Some(WsMessage::Text(text)) => serde_json::from_str(&text).unwrap(),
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

    let captured = Arc::new(Mutex::new(None));
    let mut running = PluginHarness::new()
        .config_override("app.slug", "emp_livecell_ws")
        .config_override("app.key", b64_key(97).as_str())
        .config_override("session.cookie.secure", false)
        .plugin(livecell)
        .plugin(fly)
        .boot_http(ws_ctx_capture_router(captured.clone()), Some(Router::new()))
        .await
        .unwrap();
    let livecell_ws = running
        .ws_routes()
        .iter()
        .find(|route| route.path == "/_livecell")
        .expect("livecell ws route registered")
        .handler
        .clone();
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

    let ws_ctx = capture_ws_request_context(&router, &captured, &cookie).await;
    let (in_tx, mut out_rx, server) = spawn_loopback_ws(ws_ctx, livecell_ws);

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
    in_tx
        .send(WsMessage::Text(connect_payload.to_string().into()))
        .unwrap();
    let connected = next_json_frame(&mut out_rx).await;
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
    in_tx
        .send(WsMessage::Text(event_payload.to_string().into()))
        .unwrap();
    let updated = next_json_frame(&mut out_rx).await;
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
    in_tx
        .send(WsMessage::Text(after_revoke.to_string().into()))
        .unwrap();
    let rejected = next_json_frame(&mut out_rx).await;
    assert_eq!(rejected["event_id"], "evt-ws-revoked", "{rejected}");
    assert_eq!(
        rejected["error"]["code"], "unauthorized",
        "revoked stateless identity must return unauthorized frame, not silent 503 drop: {rejected}"
    );
    let closed = tokio::time::timeout(EVENT_LIMIT, out_rx.recv())
        .await
        .expect("socket should close after unauthorized frame");
    assert!(
        matches!(closed, None | Some(WsMessage::Close(_))),
        "expected socket close after unauthorized frame, got {closed:?}"
    );

    server.abort();
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn stateless_spoke_websocket_rejects_expired_identity_with_unauthorized_frame() {
    let store = Arc::new(MemoryEntityStore::new());
    seed_employee_graph(&store, "Employee").await;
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
        .with_schema_fragment(employee_authsync_schema("Employee"))
        .with_schema_fragment(fly_access_schema_fragment())
        .with_policies(EMPLOYEE_POLICY)
        .with_principal_type("Employee");

    let captured = Arc::new(Mutex::new(None));
    let mut running = PluginHarness::new()
        .config_override("app.slug", "emp_livecell_ws_exp")
        .config_override("app.key", b64_key(98).as_str())
        .config_override("session.cookie.secure", false)
        .plugin(livecell)
        .plugin(fly)
        .boot_http(ws_ctx_capture_router(captured.clone()), Some(Router::new()))
        .await
        .unwrap();
    let livecell_ws = running
        .ws_routes()
        .iter()
        .find(|route| route.path == "/_livecell")
        .expect("livecell ws route registered")
        .handler
        .clone();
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

    let ws_ctx = capture_ws_request_context(&router, &captured, &cookie).await;
    let (in_tx, mut out_rx, server) = spawn_loopback_ws(ws_ctx, livecell_ws);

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
    in_tx
        .send(WsMessage::Text(connect_payload.to_string().into()))
        .unwrap();
    let connected = next_json_frame(&mut out_rx).await;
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
    in_tx
        .send(WsMessage::Text(after_exp.to_string().into()))
        .unwrap();
    let rejected = next_json_frame(&mut out_rx).await;
    assert_eq!(rejected["event_id"], "evt-ws-expired", "{rejected}");
    assert_eq!(
        rejected["error"]["code"], "unauthorized",
        "expired stateless identity must return unauthorized frame: {rejected}"
    );

    server.abort();
    running.shutdown().await.unwrap();
}
