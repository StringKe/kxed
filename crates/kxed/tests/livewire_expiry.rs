#![cfg(feature = "livewire")]

use futures_util::{SinkExt, StreamExt};
use kxed::plugins::livewire::{
    ComponentEvent, ComponentFuture, EventContext, Html, LiveComponent, LivewireLimits,
    LivewirePlugin, RenderContext, Viewer,
};
use kxed::{App, RuntimeConfig};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

struct ExpiringPage(Arc<AtomicUsize>);

impl LiveComponent for ExpiringPage {
    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::text("expiring")
    }

    fn drop_component<'a>(&'a mut self) -> ComponentFuture<'a> {
        self.0.fetch_add(1, Ordering::AcqRel);
        Box::pin(async { Ok(()) })
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plugin_managed_sweep_expires_an_unconnected_page() {
    let drops = Arc::new(AtomicUsize::new(0));
    let component_drops = drops.clone();
    let plugin = LivewirePlugin::with_config(LivewireLimits {
        resume_ttl: Duration::from_millis(5),
        sweep_interval: Duration::from_millis(5),
        ..LivewireLimits::default()
    })
    .unwrap()
    .page("/expiring", move || ExpiringPage(component_drops.clone()))
    .unwrap();
    let livewire = plugin.runtime();
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().unwrap())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .plugin(plugin)
        .start()
        .await
        .unwrap();
    livewire
        .mount("/expiring", None, Viewer::anonymous())
        .await
        .unwrap();

    tokio::time::timeout(Duration::from_secs(1), async {
        while drops.load(Ordering::Acquire) == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("managed Livewire sweep");
    assert_eq!(drops.load(Ordering::Acquire), 1);
    assert_eq!(livewire.sweep_expired().await, 0);
    running.shutdown().await.unwrap();
    assert_eq!(drops.load(Ordering::Acquire), 1);
}

/// 本地 WebSocket 的可达性由 socket 自身证明：不周期刷新 connection_seen，
/// engine 会按「远端连接失联」的规则把一条完全健康的空闲连接连同 page 一起回收。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_idle_local_websocket_keeps_its_page_past_both_ttls() {
    let drops = Arc::new(AtomicUsize::new(0));
    let component_drops = drops.clone();
    let plugin = LivewirePlugin::with_config(LivewireLimits {
        resume_ttl: Duration::from_millis(80),
        connection_ttl: Duration::from_millis(80),
        sweep_interval: Duration::from_millis(20),
        ..LivewireLimits::default()
    })
    .unwrap()
    .page("/idle", move || ExpiringPage(component_drops.clone()))
    .unwrap();
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().unwrap())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .plugin(plugin)
        .start()
        .await
        .unwrap();

    let page = get(running.http, "/idle").await;
    let mounted = Mounted::parse(&page);
    let (mut socket, _) =
        tokio_tungstenite::connect_async(format!("ws://{}/_livewire", running.http))
            .await
            .expect("WebSocket upgrade");
    send(&mut socket, &frame(&mounted, "connect", "connect-1")).await;
    socket
        .next()
        .await
        .expect("connect ack")
        .expect("ack frame");

    // 远超 resume_ttl 与 connection_ttl 的空闲：连接一直开着，什么都不发。
    tokio::time::sleep(Duration::from_millis(600)).await;

    send(&mut socket, &frame(&mounted, "event", "e-1")).await;
    let reply = socket.next().await.expect("reply").expect("reply frame");
    let reply: Value = serde_json::from_str(reply.to_text().unwrap()).unwrap();
    assert_eq!(reply["event_id"], "e-1", "{reply}");
    assert_eq!(reply["page"], mounted.page, "{reply}");
    assert_eq!(
        drops.load(Ordering::Acquire),
        0,
        "an open socket proves the page is still reachable"
    );
    socket.close(None).await.unwrap();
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
            page: attribute(html, "data-livewire-page"),
            connection: attribute(html, "data-livewire-connection"),
            csrf: attribute(html, "data-livewire-csrf"),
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
