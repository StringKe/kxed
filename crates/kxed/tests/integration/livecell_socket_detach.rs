//! WebSocket 连接在事件执行中被终止时，命令仍要执行到结束并记下 event_id，
//! 浏览器改走 HTTP 重发同一 event_id 才不会让组件副作用执行两次。

use super::support::{event, http, ws_send, Mounted};
use futures_util::StreamExt;
use kxed::plugins::livecell::{
    ComponentEvent, ComponentFuture, EventContext, Html, LiveComponent, LivecellPlugin,
    RenderContext,
};
use kxed::{App, RuntimeConfig};
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;

#[derive(Clone, Default)]
struct Gate {
    entered: Arc<Notify>,
    release: Arc<Notify>,
    runs: Arc<AtomicUsize>,
}

impl LiveComponent for Gate {
    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move {
            self.runs.fetch_add(1, Ordering::SeqCst);
            self.entered.notify_one();
            self.release.notified().await;
            Ok(())
        })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::text("gate")
    }
}

async fn open_connections(addr: SocketAddr) -> u64 {
    http(addr, "GET", "/metrics", None)
        .await
        .body
        .lines()
        .find_map(|line| {
            let (metric, value) = line.split_once(' ')?;
            (metric == "kxed_connections")
                .then(|| value.parse().ok())
                .flatten()
        })
        .unwrap_or(0)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_websocket_terminated_mid_event_does_not_make_the_http_replay_run_the_handler_again() {
    let gate = Gate::default();
    let factory = gate.clone();
    let plugin = LivecellPlugin::new()
        .page("/gate", move || factory.clone())
        .unwrap();
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().unwrap())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .plugin(plugin)
        .start()
        .await
        .unwrap();
    let mounted = Mounted::parse(&http(running.http, "GET", "/gate", None).await.body);
    let baseline = open_connections(running.http).await;

    let (mut socket, _) =
        tokio_tungstenite::connect_async(format!("ws://{}/_livecell", running.http))
            .await
            .expect("WebSocket upgrade");
    let mut connect = event(&mounted, 0, "connect-1", "connect", json!({}));
    connect["kind"] = json!("connect");
    connect["calls"] = json!([]);
    ws_send(&mut socket, &connect).await;
    let connected = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, socket.next())
        .await
        .expect("connect ack");
    assert!(
        matches!(
            connected,
            Some(Ok(tokio_tungstenite::tungstenite::Message::Text(_)))
        ),
        "{connected:?}"
    );

    let command = event(&mounted, 0, "once", "go", json!({}));
    ws_send(&mut socket, &command).await;
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, gate.entered.notified())
        .await
        .expect("the event reached the component");
    // RST 让服务端 writer 的下一次空闲探活写失败，从而终止整条连接任务。
    let tokio_tungstenite::MaybeTlsStream::Plain(tcp) = socket.get_ref() else {
        panic!("plain TCP WebSocket");
    };
    socket2::SockRef::from(tcp)
        .set_linger(Some(Duration::ZERO))
        .unwrap();
    drop(socket);
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while open_connections(running.http).await != baseline {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("the server terminated the WebSocket connection");

    gate.release.notify_one();
    let replay = http(
        running.http,
        "POST",
        "/_livecell",
        Some(&command.to_string()),
    )
    .await;
    assert_eq!(gate.runs.load(Ordering::SeqCst), 1, "{}", replay.body);
    assert_eq!(replay.status, 200, "{}", replay.body);
    let replay: Value = serde_json::from_str(&replay.body).unwrap();
    assert!(replay.get("error").is_none(), "{replay}");
    assert_eq!(replay["revision"], 1, "{replay}");
    running.shutdown().await.unwrap();
}
