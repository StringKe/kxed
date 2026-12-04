use futures_util::{SinkExt, StreamExt};
use kxed::config::ConfigLoader;
use serde_json::{json, Value};
use std::net::SocketAddr;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;

/// loopback 临时端口与内存 SQLite Task 存储，不读工作目录的配置文件与进程环境变量。
pub(super) fn config() -> ConfigLoader {
    [
        ("fabric.cluster.bind", "127.0.0.1:0"),
        ("fabric.gossip.bind", "127.0.0.1:0"),
        ("server.http.bind", "127.0.0.1:0"),
        ("server.tcp.bind", "127.0.0.1:0"),
        ("server.udp.bind", "127.0.0.1:0"),
        ("tasks.storage.url", "sqlite::memory:"),
    ]
    .into_iter()
    .fold(ConfigLoader::testing(), |l, (k, v)| {
        l.with_override(k, v).expect("ephemeral config override")
    })
}

pub(super) struct Client {
    socket: tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
    pub(super) corr: u64,
}

impl Client {
    pub(super) async fn connect(addr: SocketAddr) -> Self {
        let mut request = format!("ws://{addr}/_rpc/ws")
            .into_client_request()
            .unwrap();
        request.headers_mut().insert(
            "sec-websocket-protocol",
            HeaderValue::from_static("kxed-rpc"),
        );
        let (socket, _) = tokio_tungstenite::connect_async(request)
            .await
            .expect("WebSocket upgrade");
        Self { socket, corr: 1 }
    }

    pub(super) async fn send(&mut self, frame: Value) {
        self.socket
            .send(Message::Text(frame.to_string().into()))
            .await
            .unwrap();
    }

    pub(super) async fn call(&mut self, name: &str, input: Value) -> u64 {
        let corr = self.corr;
        self.corr += 1;
        self.send(json!({ "corr": corr, "kind": "call", "name": name, "input": input }))
            .await;
        corr
    }

    pub(super) async fn next(&mut self) -> Value {
        let Some(Ok(Message::Text(text))) = self.socket.next().await else {
            panic!("the WebSocket closed");
        };
        serde_json::from_str(&text).unwrap()
    }
}

pub(super) type SseStream = (
    futures_util::stream::BoxStream<'static, Result<bytes::Bytes, reqwest::Error>>,
    String,
);

pub(super) async fn next_sse(sse: &mut SseStream) -> (Option<u64>, Option<u64>, String) {
    let (raw_id, seq, _, text) = next_sse_with_id(sse).await;
    let id_seq = raw_id.and_then(|raw| {
        raw.split_once(':')
            .map_or(raw.as_str(), |(_, seq_part)| seq_part)
            .parse()
            .ok()
    });
    (id_seq, seq, text)
}

pub(super) async fn next_sse_with_id(
    (stream, buf): &mut SseStream,
) -> (Option<String>, Option<u64>, Option<String>, String) {
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        loop {
            if let Some(pos) = buf.find("\n\n") {
                let block: String = buf.drain(..pos + 2).collect();
                if block.lines().any(|l| l == "event: item") {
                    let id = block
                        .lines()
                        .find_map(|l| l.strip_prefix("id: ").map(str::to_owned));
                    let data = block
                        .lines()
                        .find_map(|l| l.strip_prefix("data: "))
                        .unwrap();
                    let f: Value = serde_json::from_str(data).unwrap();
                    let text = f["payload"]["text"].as_str().unwrap().into();
                    let epoch = f["epoch"].as_str().map(str::to_owned);
                    return (id, f["seq"].as_u64(), epoch, text);
                }
                continue;
            }
            let chunk = stream.next().await.expect("sse open").expect("chunk");
            buf.push_str(std::str::from_utf8(&chunk).unwrap());
        }
    })
    .await
    .expect("sse item in time")
}

pub(super) async fn open_sse(
    http: &reqwest::Client,
    addr: SocketAddr,
    room_id: &str,
    use_post: bool,
    last_id: Option<&str>,
) -> reqwest::Response {
    let mut req = if use_post {
        http.post(format!("http://{addr}/_rpc/rp_it.room"))
            .header("content-type", "application/json")
            .body(json!({ "id": room_id }).to_string())
    } else {
        http.get(format!("http://{addr}/api/rp/rooms/{room_id}/events"))
    };
    if let Some(id) = last_id {
        req = req.header("last-event-id", id);
    }
    req.send().await.expect("sse request")
}

pub(super) async fn say_room(http: &reqwest::Client, addr: SocketAddr, room_id: &str, text: &str) {
    let resp = http
        .post(format!("http://{addr}/_rpc/rp_it.say_in"))
        .header("last-event-id", "not-a-seq")
        .json(&json!({ "id": room_id, "text": text }))
        .send()
        .await
        .expect("publish");
    assert_eq!(resp.status(), 200);
}
