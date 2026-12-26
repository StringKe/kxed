use super::super::employee_principal_cases::{employee_authsync_schema, seed_employee_graph};
use super::super::test_spoke_sso;
use super::{
    EMPLOYEE_POLICY, WsSpokePage, attr, next_json_frame, seal_cookie, serve_ws_router,
    ws_upgrade_router,
};
use crate::auth::MemoryEntityStore;
use crate::livecell::fly::tests::sso::{b64_key, send};
use crate::livecell::{FlyAccountPlugin, LivecellPlugin, Tenancy, fly_access_schema_fragment};
use futures_util::SinkExt;
use kxed_core::http::{HeaderValue, Router, StatusCode, header};
use kxed_core::testing::PluginHarness;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const EXPIRY_WAIT: Duration = Duration::from_secs(3);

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
        let _ = serve_ws_router(listener, router).await;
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
