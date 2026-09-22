#![cfg(feature = "livecell")]

use futures_util::{SinkExt, StreamExt};
use kxed::plugins::livecell::{
    ComponentEvent, ComponentFuture, EventContext, Html, LiveComponent, LivecellPlugin,
    RenderContext,
};
use kxed::{App, RuntimeConfig};
use serde_json::{json, Value};
use std::net::SocketAddr;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Default)]
struct LargePage {
    body: String,
}

impl LiveComponent for LargePage {
    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move {
            if event.target != "expand" {
                return Err("unknown event".to_string());
            }
            self.body = "x".repeat(2 * 1024 * 1024);
            Ok(())
        })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::text(&self.body)
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn websocket_reassembles_a_livecell_response_larger_than_one_frame() {
    let plugin = LivecellPlugin::new()
        .page("/large", LargePage::default)
        .unwrap();
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().unwrap())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .plugin(plugin)
        .start()
        .await
        .unwrap();
    let html = get(running.http, "/large").await;
    let mounted = Mounted::parse(&html);
    let (mut socket, _) =
        tokio_tungstenite::connect_async(format!("ws://{}/_livecell", running.http))
            .await
            .unwrap();

    let mut connect = event(&mounted, 0, "connect-large", "connect");
    connect["kind"] = json!("connect");
    connect["calls"] = json!([]);
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            connect.to_string().into(),
        ))
        .await
        .unwrap();
    let connected = socket.next().await.unwrap().unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(connected.to_text().unwrap()).unwrap()["event_id"],
        "connect-large"
    );

    let request = event(&mounted, 0, "expand-large", "expand");
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            request.to_string().into(),
        ))
        .await
        .unwrap();
    let response = chunked_message(&mut socket).await;
    assert_eq!(response["event_id"], "expand-large");
    assert_eq!(response["revision"], 1);
    assert!(response["effects"][0]["html"].as_str().unwrap().len() > 1024 * 1024);

    socket.close(None).await.unwrap();
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn http_commands_reject_the_whole_body_over_the_livecell_limit() {
    let plugin = LivecellPlugin::new()
        .page("/large", LargePage::default)
        .unwrap();
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().unwrap())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .plugin(plugin)
        .start()
        .await
        .unwrap();
    let body = "x".repeat(64 * 1024 + 1);
    for method in ["POST", "QUERY"] {
        let response = raw_request(running.http, method, "/_livecell", &body).await;
        assert!(response.starts_with("HTTP/1.1 413"), "{response}");
        assert!(response.contains("Livecell message exceeds 65536 bytes"));
        assert!(response.contains("application/json"));
    }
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

fn event(mounted: &Mounted, revision: u64, event_id: &str, target: &str) -> Value {
    json!({
        "version": 1,
        "connection": mounted.connection,
        "page": mounted.page,
        "csrf": mounted.csrf,
        "revision": revision,
        "event_id": event_id,
        "kind": "event",
        "target": target,
        "payload": {},
        "updates": [],
        "calls": [{"method": target, "params": [], "metadata": {}}]
    })
}

async fn chunked_message(
    socket: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
) -> Value {
    let mut parts: Vec<Option<String>> = Vec::new();
    loop {
        let frame = socket.next().await.unwrap().unwrap();
        let chunk: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
        assert_eq!(chunk["$kxed"], "chunk");
        let total = chunk["total"].as_u64().unwrap() as usize;
        if parts.is_empty() {
            parts.resize(total, None);
        }
        let index = chunk["index"].as_u64().unwrap() as usize;
        parts[index] = Some(chunk["data"].as_str().unwrap().to_string());
        if parts.iter().all(Option::is_some) {
            let mut bytes = Vec::new();
            for part in parts {
                for pair in part.unwrap().as_bytes().as_chunks::<2>().0 {
                    bytes.push(u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap());
                }
            }
            return serde_json::from_slice(&bytes).unwrap();
        }
    }
}

async fn get(addr: SocketAddr, path: &str) -> String {
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    stream
        .write_all(
            format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n").as_bytes(),
        )
        .await
        .unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).await.unwrap();
    String::from_utf8(response)
        .unwrap()
        .split_once("\r\n\r\n")
        .unwrap()
        .1
        .to_string()
}

async fn raw_request(addr: SocketAddr, method: &str, path: &str, body: &str) -> String {
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    stream
        .write_all(
            format!(
                "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .as_bytes(),
        )
        .await
        .unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).await.unwrap();
    String::from_utf8(response).unwrap()
}

fn attribute(html: &str, name: &str) -> String {
    let value = html.split_once(&format!("{name}=\"")).unwrap().1;
    value.split_once('"').unwrap().0.to_string()
}
