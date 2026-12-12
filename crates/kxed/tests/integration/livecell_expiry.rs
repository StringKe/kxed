use futures_util::{SinkExt, StreamExt};
use kxed::axum::extract::Request;
use kxed::axum::middleware::Next;
use kxed::http::RequestContext;
use kxed::identity::Identity;
use kxed::plugin::{HttpStage, Plugin, PluginRun};
use kxed::plugins::livecell::{
    ComponentEvent, EventCtx, LiveComponent, LiveResult, LivecellLimits, LivecellPlugin, RenderCtx,
    RenderSink, Viewer,
};
use kxed::App;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

struct ExpiringPage(Arc<AtomicUsize>);

impl LiveComponent for ExpiringPage {
    async fn event(&mut self, _event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_text("expiring");
    }

    async fn drop_component(&mut self) -> LiveResult {
        self.0.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plugin_managed_sweep_expires_an_unconnected_page() {
    let drops = Arc::new(AtomicUsize::new(0));
    let component_drops = drops.clone();
    let plugin = LivecellPlugin::with_limits(LivecellLimits {
        resume_idle_timeout: Duration::from_millis(5),
        sweep_interval: Duration::from_millis(5),
        ..LivecellLimits::default()
    })
    .unwrap()
    .page("/expiring", move || ExpiringPage(component_drops.clone()))
    .unwrap();
    let livecell = plugin.runtime();
    let running = App::new()
        .config(crate::ephemeral::config())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .plugin(plugin)
        .start()
        .await
        .unwrap();
    livecell
        .mount("/expiring", None, Viewer::anonymous())
        .await
        .unwrap();

    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while drops.load(Ordering::Acquire) == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("managed Livecell sweep");
    assert_eq!(drops.load(Ordering::Acquire), 1);
    assert_eq!(livecell.sweep_expired().await, 0);
    running.shutdown().await.unwrap();
    assert_eq!(drops.load(Ordering::Acquire), 1);
}

/// recovery 关闭时对已回收 page 的重连不能只是一次无声关闭：浏览器会按退避对死 page 无限重连。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_websocket_connect_to_a_swept_page_answers_page_gone() {
    let drops = Arc::new(AtomicUsize::new(0));
    let component_drops = drops.clone();
    let plugin = LivecellPlugin::with_limits(LivecellLimits {
        resume_idle_timeout: Duration::from_millis(5),
        sweep_interval: Duration::from_millis(5),
        ..LivecellLimits::default()
    })
    .unwrap()
    .page("/expiring", move || ExpiringPage(component_drops.clone()))
    .unwrap();
    let running = App::new()
        .config(crate::ephemeral::config())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .plugin(plugin)
        .start()
        .await
        .unwrap();
    let mounted = Mounted::parse(&get(running.http, "/expiring").await);
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while drops.load(Ordering::Acquire) == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("managed Livecell sweep");

    let (mut socket, _) =
        tokio_tungstenite::connect_async(format!("ws://{}/_livecell", running.http))
            .await
            .expect("WebSocket upgrade");
    send(&mut socket, &frame(&mounted, "connect", "connect-1")).await;
    let reply = socket.next().await.expect("reply").expect("reply frame");
    let reply: Value = serde_json::from_str(reply.to_text().unwrap()).unwrap();
    assert_eq!(reply["error"]["code"], "page_gone", "{reply}");
    assert_eq!(reply["event_id"], "connect-1", "{reply}");
    assert_eq!(reply["page"], mounted.page, "{reply}");
    assert_eq!(reply["revision"], 0, "{reply}");
    running.shutdown().await.unwrap();
}

/// 本地 WebSocket 的可达性由底层 socket 自身维持：需周期刷新 `connection_seen`，避免空闲健康连接与关联 page 被按远端连接失联规则误回收。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_idle_local_websocket_keeps_its_page_past_both_ttls() {
    let drops = Arc::new(AtomicUsize::new(0));
    let component_drops = drops.clone();
    // keepalive 每 ttl/3 刷新一次，进程被调度挂起超过 2/3 ttl 时健康连接也会被回收：ttl 取 1s，让并发负载下的调度停顿远小于这个余量。
    let plugin = LivecellPlugin::with_limits(LivecellLimits {
        resume_idle_timeout: Duration::from_secs(1),
        connection_idle_timeout: Duration::from_secs(1),
        sweep_interval: Duration::from_millis(20),
        ..LivecellLimits::default()
    })
    .unwrap()
    .page("/idle", move || ExpiringPage(component_drops.clone()))
    .unwrap();
    let running = App::new()
        .config(crate::ephemeral::config())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .plugin(plugin)
        .start()
        .await
        .unwrap();

    let page = get(running.http, "/idle").await;
    let mounted = Mounted::parse(&page);
    let (mut socket, _) =
        tokio_tungstenite::connect_async(format!("ws://{}/_livecell", running.http))
            .await
            .expect("WebSocket upgrade");
    send(&mut socket, &frame(&mounted, "connect", "connect-1")).await;
    socket
        .next()
        .await
        .expect("connect ack")
        .expect("ack frame");

    // 见证页连过 WebSocket 后断开，与空闲页同一份 ttl：它被 sweep 回收即证明空闲已越过两个 ttl，不靠本机 sleep 估算。
    let witness = Mounted::parse(&get(running.http, "/idle").await);
    let (mut witness_socket, _) =
        tokio_tungstenite::connect_async(format!("ws://{}/_livecell", running.http))
            .await
            .expect("witness WebSocket upgrade");
    send(
        &mut witness_socket,
        &frame(&witness, "connect", "connect-1"),
    )
    .await;
    witness_socket
        .next()
        .await
        .expect("witness connect ack")
        .expect("witness ack frame");
    witness_socket.close(None).await.unwrap();
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while drops.load(Ordering::Acquire) == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the disconnected witness page is swept");

    send(&mut socket, &frame(&mounted, "event", "e-1")).await;
    let reply = socket.next().await.expect("reply").expect("reply frame");
    let reply: Value = serde_json::from_str(reply.to_text().unwrap()).unwrap();
    assert_eq!(reply["event_id"], "e-1", "{reply}");
    assert_eq!(reply["page"], mounted.page, "{reply}");
    assert_eq!(
        drops.load(Ordering::Acquire),
        1,
        "only the witness is swept: an open socket proves the page is still reachable"
    );
    socket.close(None).await.unwrap();
    running.shutdown().await.unwrap();
}

/// 每个请求签发一张自请求时刻起有效期固定的凭据，模拟 JWT 的 exp。
struct ExpiringCredential(Duration);

impl Plugin for ExpiringCredential {
    async fn start(&mut self, ctx: PluginRun) -> kxed::plugin::PluginResult {
        let lifetime = self.0;
        ctx.http_transform(HttpStage::Authentication, move |graphs| {
            graphs.layer_all(kxed::axum::middleware::from_fn(
                move |request: Request, next: Next| async move {
                    let context = request.extensions().get::<RequestContext>().cloned();
                    let guard = kxed::identity::GuardName::new("user").unwrap();
                    let identity = Identity::new(guard, "alice", "bearer").unwrap();
                    let expires_at = SystemTime::now() + lifetime;
                    context
                        .expect("framework request context")
                        .set_identity(Arc::new(identity.with_expires_at(expires_at)))
                        .unwrap();
                    next.run(request).await
                },
            ))
        })
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_websocket_closes_once_its_self_contained_credential_expires() {
    let drops = Arc::new(AtomicUsize::new(0));
    let component_drops = drops.clone();
    let plugin = LivecellPlugin::with_limits(LivecellLimits {
        connection_idle_timeout: Duration::from_millis(150),
        ..LivecellLimits::default()
    })
    .unwrap()
    .page("/expiring", move || ExpiringPage(component_drops.clone()))
    .unwrap();
    let lifetime = Duration::from_secs(1);
    let running = App::new()
        .config(crate::ephemeral::config())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .plugin(ExpiringCredential(lifetime))
        .plugin(plugin)
        .start()
        .await
        .unwrap();
    let mounted = Mounted::parse(&get(running.http, "/expiring").await);
    let upgraded = SystemTime::now();
    let (mut socket, _) =
        tokio_tungstenite::connect_async(format!("ws://{}/_livecell", running.http))
            .await
            .expect("WebSocket upgrade");
    send(&mut socket, &frame(&mounted, "connect", "connect-1")).await;
    let ack = socket
        .next()
        .await
        .expect("connect ack")
        .expect("ack frame");
    assert!(ack.is_text(), "{ack:?}");
    let closed = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        let mut last = Value::Null;
        loop {
            match socket.next().await {
                None | Some(Err(_)) => return last,
                Some(Ok(message)) if message.is_close() => return last,
                Some(Ok(message)) => {
                    last = serde_json::from_str(message.to_text().unwrap()).unwrap();
                }
            }
        }
    })
    .await;
    let last = closed.expect("the socket outlived its credential");
    assert!(SystemTime::now() >= upgraded + lifetime);
    // 浏览器只把裸关闭当作断线重连，认证失效必须先有一条可识别的回执。
    assert_eq!(last["error"]["code"], "unauthorized", "{last}");
    assert_eq!(last["event_id"], "connect-1", "{last}");
    assert_eq!(last["page"], mounted.page, "{last}");
    running.shutdown().await.unwrap();
}

struct Mounted {
    page: String,
    connection: String,
    csrf: String,
}

impl Mounted {
    fn parse(html: &str) -> Self {
        Self {
            page: attribute(html, "data-livecell-page"),
            connection: attribute(html, "data-livecell-connection"),
            csrf: attribute(html, "data-livecell-csrf"),
        }
    }
}

fn attribute(html: &str, name: &str) -> String {
    let marker = format!("{name}=\"");
    let value = html.split_once(&marker).expect("attribute").1;
    value.split_once('"').expect("attribute end").0.to_string()
}

fn frame(mounted: &Mounted, kind: &str, event_id: &str) -> Value {
    // event 帧必须携带至少一个 operation，协议层对空 event 直接判 MissingOperations。
    let calls = if kind == "event" {
        json!([{ "method": "noop", "params": [], "metadata": {} }])
    } else {
        json!([])
    };
    json!({
        "version": 1,
        "connection": mounted.connection,
        "page": mounted.page,
        "csrf": mounted.csrf,
        "revision": 0,
        "event_id": event_id,
        "kind": kind,
        "target": "noop",
        "payload": {},
        "updates": [],
        "calls": calls,
    })
}

async fn send(
    socket: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
    message: &Value,
) {
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            message.to_string().into(),
        ))
        .await
        .expect("send frame");
}

async fn get(addr: std::net::SocketAddr, path: &str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let request = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).await.unwrap();
    let response = String::from_utf8(response).unwrap();
    response.split_once("\r\n\r\n").unwrap().1.to_string()
}
