use axum::extract::Path;
use futures_util::{SinkExt, StreamExt};
use kxed::audit::{current_actor, Actor};
use kxed::plugins::auth::{AuthGuards, AuthPrincipal, LoginOptions};
use kxed::plugins::livecell::{
    ComponentEvent, ComponentFuture, EventContext, Html, LiveComponent, RenderContext,
};
use kxed::plugins::session::Session;
use kxed::{ConfigLoader, RequestContext, RuntimeConfig};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Message};

pub(super) type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

pub(super) type Seen = Arc<Mutex<Vec<Actor>>>;

/// 组件回调记下审计操作者，被拒的命令不会留下记录；渲染文本区分不同页面。
pub(super) struct Probe(pub Seen, pub &'static str);

impl LiveComponent for Probe {
    fn event<'a>(
        &'a mut self,
        _: ComponentEvent,
        _: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        self.0.lock().unwrap().push(current_actor());
        Box::pin(async { Ok(()) })
    }

    fn render(&self, _: RenderContext<'_>) -> Html {
        Html::text(self.1)
    }
}

pub(super) async fn login(
    Path((guard, subject)): Path<(String, String)>,
    context: RequestContext,
    session: Session,
) -> &'static str {
    let sessions = context
        .state::<AuthGuards>()
        .unwrap()
        .get(&guard)
        .unwrap()
        .clone();
    sessions
        .login(
            &session,
            AuthPrincipal::new(subject),
            LoginOptions::default(),
        )
        .await
        .unwrap();
    "ok"
}

pub(super) fn config(overrides: &[(&str, Value)]) -> RuntimeConfig {
    let mut loader = ConfigLoader::testing();
    for (key, value) in [
        ("tasks.storage.url", json!("sqlite::memory:")),
        ("fabric.cluster.bind", json!("127.0.0.1:0")),
        ("fabric.gossip.bind", json!("127.0.0.1:0")),
        ("server.tcp.bind", json!("127.0.0.1:0")),
        ("server.udp.bind", json!("127.0.0.1:0")),
        ("server.http.bind", json!("127.0.0.1:0")),
        // 页面与测试登录入口默认公开，各用例用 required_paths 或 guard_paths 声明受保护部分。
        ("auth.default_policy", json!("anonymous")),
    ]
    .into_iter()
    .chain(overrides.iter().cloned())
    {
        loader = loader.with_override(key, value).unwrap();
    }
    RuntimeConfig::from_repository(loader.load().unwrap()).unwrap()
}

/// 首屏 HTML 里浏览器回显给服务端的页面凭据。
pub(super) struct Page {
    pub html: String,
    pub page: String,
    pub connection: String,
    pub csrf: String,
}

impl Page {
    pub(super) fn attribute(&self, name: &str) -> String {
        attribute(&self.html, name)
    }

    pub(super) fn frame(&self, kind: &str, event_id: &str, target: &str) -> Value {
        json!({
            "version": 1, "kind": kind, "event_id": event_id, "target": target, "revision": 0,
            "page": self.page, "connection": self.connection, "csrf": self.csrf,
        })
    }
}

fn attribute(html: &str, name: &str) -> String {
    html.split_once(&format!("{name}=\""))
        .unwrap()
        .1
        .split_once('"')
        .unwrap()
        .0
        .to_string()
}

pub(super) struct Browser {
    pub address: SocketAddr,
    pub cookies: BTreeMap<String, String>,
}

impl Browser {
    pub(super) fn new(address: SocketAddr) -> Self {
        Self {
            address,
            cookies: BTreeMap::new(),
        }
    }

    fn cookie(&self) -> String {
        self.cookies
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect::<Vec<_>>()
            .join("; ")
    }

    pub(super) async fn get(&mut self, path: &str) -> String {
        let (status, body) = self.get_status(path).await;
        assert_eq!(status, 200, "GET {path}: {body}");
        body
    }

    pub(super) async fn get_status(&mut self, path: &str) -> (u16, String) {
        self.send("GET", path, "").await
    }

    pub(super) async fn post(&mut self, path: &str, body: &Value) -> (u16, String) {
        self.send("POST", path, &body.to_string()).await
    }

    async fn send(&mut self, method: &str, path: &str, body: &str) -> (u16, String) {
        let mut stream = tokio::net::TcpStream::connect(self.address).await.unwrap();
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nCookie: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            self.address,
            self.cookie(),
            body.len()
        );
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes).await.unwrap();
        let text = String::from_utf8(bytes).unwrap();
        let (headers, body) = text.split_once("\r\n\r\n").unwrap();
        let status = headers
            .split(' ')
            .nth(1)
            .and_then(|code| code.parse().ok())
            .unwrap();
        for line in headers
            .lines()
            .filter(|line| line.to_ascii_lowercase().starts_with("set-cookie:"))
        {
            let pair = line
                .split_once(':')
                .unwrap()
                .1
                .trim()
                .split(';')
                .next()
                .unwrap();
            let (name, value) = pair.split_once('=').unwrap();
            self.cookies.insert(name.to_string(), value.to_string());
        }
        (status, body.to_string())
    }

    pub(super) async fn open(&mut self, path: &str) -> Page {
        let html = self.get(path).await;
        Page {
            page: attribute(&html, "data-livecell-page"),
            connection: attribute(&html, "data-livecell-connection"),
            csrf: attribute(&html, "data-livecell-csrf"),
            html,
        }
    }

    pub(super) async fn socket(&self, origin: Option<&str>) -> Socket {
        let mut request = format!("ws://{}/_livecell", self.address)
            .into_client_request()
            .unwrap();
        request
            .headers_mut()
            .insert("Cookie", self.cookie().parse().unwrap());
        if let Some(origin) = origin {
            request
                .headers_mut()
                .insert("Origin", origin.parse().unwrap());
        }
        tokio_tungstenite::connect_async(request).await.unwrap().0
    }

    /// 打开页面并用首帧建立 WebSocket 连接；返回之后可发送的 event 帧与首帧回复，被拒时回复为 `None`。
    pub(super) async fn connect(
        &mut self,
        path: &str,
        guard: Option<&str>,
    ) -> (Socket, Value, Option<Value>) {
        let page = self.open(path).await;
        let mut socket = self.socket(None).await;
        let mut frame = page.frame("connect", "connect", "connect");
        if let Some(guard) = guard {
            frame["guard"] = json!(guard);
        }
        send(&mut socket, &frame).await;
        let reply = next(&mut socket).await;
        frame["kind"] = json!("event");
        frame["event_id"] = json!("probe");
        frame["target"] = json!("probe");
        frame["calls"] = json!([{"method": "probe"}]);
        (socket, frame, reply)
    }
}

pub(super) async fn send(socket: &mut Socket, frame: &Value) {
    assert!(
        try_send(socket, frame).await,
        "socket closed before {frame}"
    );
}

/// 服务端可能已关闭连接，此时返回 false。
pub(super) async fn try_send(socket: &mut Socket, frame: &Value) -> bool {
    socket
        .send(Message::Text(frame.to_string().into()))
        .await
        .is_ok()
}

/// 下一条文本帧；连接关闭或收到非文本帧时为 `None`。
pub(super) async fn next(socket: &mut Socket) -> Option<Value> {
    match tokio::time::timeout(Duration::from_secs(5), socket.next())
        .await
        .expect("frame or close")
    {
        Some(Ok(Message::Text(text))) => Some(serde_json::from_str(&text).unwrap()),
        _ => None,
    }
}
