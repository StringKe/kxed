//! `/_rpc/ws` 的传输层行为：与 HTTP 同一份 procedure 合同、按 `corr` 多路复用、错误帧同形与 Bearer 子协议。

#[path = "rpc_ws_versions.rs"]
mod rpc_ws_versions;
use futures_util::{SinkExt, StreamExt};
use kxed::plugins::auth::{
    AuthError, AuthGuards, AuthPlugin, AuthPrincipal, AuthSessionValidator, LoginOptions,
    MemoryAuthStore, StoredAuthSession,
};
use kxed::prelude::*;
use serde_json::{json, Value};
use std::net::SocketAddr;
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, http::HeaderValue, Message};

struct Active;

impl AuthSessionValidator for Active {
    async fn is_valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
        Ok(true)
    }
}

#[query(name = "ws_it.ping", public)]
async fn ping(_ctx: &AppCtx) -> Result<String, AppErr> {
    Ok("pong".to_owned())
}

#[query(name = "ws_it.whoami")]
async fn whoami(ctx: &AppCtx) -> Result<String, AppErr> {
    Ok(ctx.require_identity().await?.subject().to_owned())
}

#[derive(Debug, Serialize, Deserialize, Validate, ToSchema)]
pub struct Echo {
    #[garde(length(chars, min = 1, max = 32))]
    pub text: String,
}

#[mutation(name = "ws_it.echo")]
async fn echo(_ctx: &AppCtx, input: Echo) -> Result<String, AppErr> {
    Ok(input.text)
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct Tick {
    pub n: u64,
}

#[subscription(name = "ws_it.ticks")]
async fn ticks(_ctx: &AppCtx) -> Result<Streamed<Tick>, AppErr> {
    Ok(Streamed::new(futures_util::stream::iter(
        (0..3).map(|n| Ok(Tick { n })),
    )))
}

#[subscription(name = "ws_it.forever")]
async fn forever(_ctx: &AppCtx) -> Result<Streamed<Tick>, AppErr> {
    Ok(Streamed::new(futures_util::stream::pending()))
}

#[mutation(name = "ws_it.internal", internal)]
async fn internal_only(_ctx: &AppCtx) -> Result<String, AppErr> {
    Ok("internal".to_owned())
}

async fn issue_for(running: &kxed::app::Running, subject: &str) -> String {
    running
        .require_state::<AuthGuards>()
        .unwrap()
        .get("user")
        .expect("default guard")
        .issue_token(AuthPrincipal::new(subject), LoginOptions::default())
        .await
        .unwrap()
        .token
        .expose_secret()
        .to_owned()
}

async fn started() -> (kxed::app::Running, SocketAddr, String) {
    let auth = AuthPlugin::new().with_store(MemoryAuthStore::new(16).unwrap(), Active);
    let config = crate::ephemeral::config()
        .with_override("app.key", kxed::crypto::AppKey::generate_base64().unwrap())
        .expect("app key override");
    let running = App::new()
        .config(config)
        .plugin(auth)
        .start()
        .await
        .expect("start");
    let addr = running.http_addr();
    let token = issue_for(&running, "7").await;
    (running, addr, token)
}

type WsStream =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

struct Client {
    socket: WsStream,
    corr: u64,
}

impl Client {
    async fn anonymous(addr: SocketAddr) -> Self {
        Self::with_protocols(addr, &["kxed-rpc"]).await
    }

    async fn with_bearer(addr: SocketAddr, token: &str) -> Self {
        Self::with_protocols(addr, &["kxed-rpc", &format!("bearer.{token}")]).await
    }

    async fn with_protocols(addr: SocketAddr, protocols: &[&str]) -> Self {
        let mut req = format!("ws://{addr}/_rpc/ws")
            .into_client_request()
            .unwrap();
        let val = HeaderValue::from_str(&protocols.join(", ")).unwrap();
        req.headers_mut().insert("sec-websocket-protocol", val);
        let (socket, _) = tokio_tungstenite::connect_async(req)
            .await
            .expect("upgrade");
        Self { socket, corr: 1 }
    }

    async fn send(&mut self, frame: Value) {
        self.socket
            .send(Message::Text(frame.to_string().into()))
            .await
            .unwrap();
    }

    async fn call(&mut self, name: &str, input: Value) -> u64 {
        let corr = self.corr;
        self.corr += 1;
        self.send(json!({ "corr": corr, "kind": "call", "name": name, "input": input }))
            .await;
        corr
    }

    async fn next_frame(&mut self) -> Value {
        loop {
            let message = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, self.socket.next())
                .await
                .expect("a frame before the deadline")
                .expect("the socket stays open")
                .expect("a readable frame");
            match message {
                Message::Text(text) => return serde_json::from_str(&text).unwrap(),
                Message::Ping(_) | Message::Pong(_) => continue,
                other => panic!("unexpected message: {other:?}"),
            }
        }
    }

    async fn call_outcome(&mut self, name: &str, input: Value) -> Result<Value, Value> {
        let corr = self.call(name, input).await;
        let mut value = Value::Null;
        loop {
            let frame = self.next_frame().await;
            assert_eq!(frame["corr"], corr, "{frame}");
            match frame["kind"].as_str().unwrap() {
                "item" => value = frame["payload"].clone(),
                "done" => return Ok(value),
                "error" => return Err(frame["payload"].clone()),
                other => panic!("unexpected frame kind {other}: {frame}"),
            }
        }
    }

    async fn call_value(&mut self, name: &str, input: Value) -> Value {
        self.call_outcome(name, input).await.expect("ok frame")
    }

    async fn call_error(&mut self, name: &str, input: Value) -> Value {
        self.call_outcome(name, input)
            .await
            .expect_err("error frame")
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_public_query_answers_over_websocket() {
    let (running, addr, _) = started().await;
    let mut client = Client::anonymous(addr).await;
    assert_eq!(client.call_value("ws_it.ping", Value::Null).await, "pong");
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_anonymous_call_reports_the_http_error_body() {
    let (running, addr, _) = started().await;
    let mut client = Client::anonymous(addr).await;
    let body = client.call_error("ws_it.whoami", Value::Null).await;
    assert_eq!(body["status"], 401, "{body}");
    assert!(body["error"].is_string(), "{body}");
    assert!(body["message"].is_string(), "{body}");
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_mutation_runs_the_same_validation_as_http() {
    let (running, addr, token) = started().await;
    let mut client = Client::with_bearer(addr, &token).await;
    assert_eq!(
        client
            .call_value("ws_it.echo", json!({ "text": "hello" }))
            .await,
        "hello"
    );
    let body = client.call_error("ws_it.echo", json!({ "text": "" })).await;
    assert_eq!(body["status"], 422, "{body}");
    assert!(body["fields"]["text"].is_array(), "{body}");
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_subscription_yields_each_item_then_done() {
    let (running, addr, token) = started().await;
    let mut client = Client::with_bearer(addr, &token).await;
    let corr = client.call("ws_it.ticks", Value::Null).await;
    let mut seen = Vec::new();
    loop {
        let frame = client.next_frame().await;
        assert_eq!(frame["corr"], corr, "{frame}");
        match frame["kind"].as_str().unwrap() {
            "item" => seen.push(frame["payload"]["n"].as_u64().unwrap()),
            "done" => break,
            "error" => panic!("unexpected error frame: {frame}"),
            other => panic!("unexpected frame kind {other}: {frame}"),
        }
    }
    assert_eq!(seen, [0, 1, 2]);
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_ack_open_call_announces_the_kind_of_an_admitted_stream_only() {
    let (running, addr, token) = started().await;
    let mut client = Client::with_bearer(addr, &token).await;
    let ask = |corr: u64, name: &str| json!({ "corr": corr, "kind": "call", "name": name, "ack_open": true });
    // 一条还没有数据的订阅也先收到 open，客户端不必等第一条数据才知道断线后能否重订。
    client.send(ask(10, "ws_it.forever")).await;
    assert_eq!(
        client.next_frame().await,
        json!({ "corr": 10, "kind": "open", "procedure_kind": "subscription" })
    );
    client.send(ask(11, "ws_it.ping")).await;
    let first = client.next_frame().await;
    assert_eq!(first["corr"], 11, "{first}");
    assert_eq!(
        first["kind"], "item",
        "a unary result never announces its kind: {first}"
    );

    let mut anonymous = Client::anonymous(addr).await;
    anonymous.send(ask(12, "ws_it.ticks")).await;
    let rejected = anonymous.next_frame().await;
    assert_eq!(
        rejected["kind"], "error",
        "a rejected call reveals no kind: {rejected}"
    );
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_calls_are_matched_by_corr() {
    let (running, addr, token) = started().await;
    let mut client = Client::with_bearer(addr, &token).await;
    let first = client.call("ws_it.ticks", Value::Null).await;
    let second = client.call("ws_it.ping", Value::Null).await;
    let mut series = Vec::new();
    let mut pong = Value::Null;
    for _ in 0..5 {
        let frame = client.next_frame().await;
        if frame["corr"] == first {
            match frame["kind"].as_str().unwrap() {
                "item" => series.push(frame["payload"]["n"].as_u64().unwrap()),
                "done" => {}
                other => panic!("unexpected frame kind {other}: {frame}"),
            }
        } else {
            assert_eq!(frame["corr"], second, "{frame}");
            match frame["kind"].as_str().unwrap() {
                "item" => pong = frame["payload"].clone(),
                "done" => {}
                other => panic!("unexpected frame kind {other}: {frame}"),
            }
        }
    }
    assert_eq!(series, [0, 1, 2]);
    assert_eq!(pong, "pong");
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancelling_a_call_keeps_the_connection_usable() {
    let (running, addr, token) = started().await;
    let mut client = Client::with_bearer(addr, &token).await;
    let corr = client.call("ws_it.forever", Value::Null).await;
    client.send(json!({ "corr": corr, "kind": "cancel" })).await;
    assert_eq!(client.call_value("ws_it.ping", Value::Null).await, "pong");
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unknown_and_internal_names_answer_the_same_error() {
    let (running, addr, token) = started().await;
    let mut client = Client::with_bearer(addr, &token).await;
    let missing = client.call_error("ws_it.missing", Value::Null).await;
    let internal = client.call_error("ws_it.internal", Value::Null).await;
    assert_eq!(missing, internal);
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_bad_frame_reports_bad_frame_and_the_connection_survives() {
    let (running, addr, _) = started().await;
    let mut client = Client::anonymous(addr).await;
    client.send(json!("not a frame")).await;
    let frame = client.next_frame().await;
    assert_eq!(frame["corr"], 0, "{frame}");
    assert_eq!(frame["payload"]["error"], "rpc_invalid_frame", "{frame}");
    assert_eq!(client.call_value("ws_it.ping", Value::Null).await, "pong");
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_bearer_subprotocol_authenticates_the_connection_and_auth_frames_rotate_credentials() {
    let (running, addr, first_token) = started().await;
    let mut subproto_client = Client::with_bearer(addr, &first_token).await;
    assert_eq!(
        subproto_client
            .call_value("ws_it.whoami", Value::Null)
            .await,
        "7"
    );

    let second_token = issue_for(&running, "9").await;
    let mut client = Client::anonymous(addr).await;
    assert_eq!(
        client.call_error("ws_it.whoami", Value::Null).await["status"],
        401
    );
    client
        .send(json!({ "kind": "auth", "bearer": first_token }))
        .await;
    assert_eq!(client.call_value("ws_it.whoami", Value::Null).await, "7");
    client
        .send(json!({ "kind": "auth", "bearer": second_token }))
        .await;
    assert_eq!(client.call_value("ws_it.whoami", Value::Null).await, "9");
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_invalid_bearer_closes_the_connection() {
    let (running, addr, _) = started().await;
    let mut client = Client::with_bearer(addr, "not-a-token").await;
    let closed = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, client.socket.next())
        .await
        .expect("the server closes the connection");
    assert!(
        matches!(closed, None | Some(Ok(Message::Close(_)))),
        "unexpected message: {closed:?}"
    );
    running.shutdown().await.unwrap();
}
