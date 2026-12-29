use futures_util::{SinkExt, StreamExt};
use kxed::App;
use kxed::plugins::livecell::{
    ComponentEvent, EventCtx, LiveComponent, LiveError, LiveResult, LivecellPlugin, RenderCtx,
    RenderSsr,
};
use serde_json::{Value, json};
use std::net::SocketAddr;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct Notifier;

impl LiveComponent for Notifier {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if event.target != "notify" {
            return Err(LiveError::not_found("unknown event"));
        }
        ctx.notify("success", "page notification");
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> impl RenderSsr {
        "notifier"
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn browser_cookie_mounts_multiple_pages_in_one_livecell_session() {
    let plugin = LivecellPlugin::new()
        .page("/notifier", || Notifier)
        .unwrap();
    let running = App::new()
        .config(crate::ephemeral::config())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .plugin(plugin)
        .start()
        .await
        .unwrap();

    let first_response = get(running.http, "/notifier", None).await;
    assert_eq!(first_response.status, 200);
    let cookie = response_header(&first_response.headers, "set-cookie");
    assert!(cookie.contains("HttpOnly"));
    assert!(cookie.contains("SameSite=Lax"));
    let cookie_pair = cookie.split_once(';').unwrap().0;
    let first = Mounted::parse(&first_response.body);

    let second_response = get(running.http, "/notifier", Some(cookie_pair)).await;
    assert_eq!(second_response.status, 200);
    let second = Mounted::parse(&second_response.body);
    assert_ne!(first.page, second.page);
    assert!(!first_response.body.contains("data-livecell-session"));

    let mut first_socket = connect(running.http, &first, "connect-first").await;
    let mut second_socket = connect(running.http, &second, "connect-second").await;
    let request = event(&first, "notify-first", "notify");
    first_socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            request.to_string().into(),
        ))
        .await
        .unwrap();

    let first_message = message(&mut first_socket).await;
    assert_eq!(first_message["event_id"], "notify-first");
    assert!(
        first_message["effects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|effect| effect["target"] == "livecell-notifications")
    );
    let request = event(&second, "notify-second", "notify");
    second_socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            request.to_string().into(),
        ))
        .await
        .unwrap();
    let second_message = message(&mut second_socket).await;
    assert_eq!(second_message["event_id"], "notify-second");
    let second_message = second_message.to_string();
    assert!(second_message.contains("page notification"));
    assert_eq!(second_message.matches("data-notification-id=").count(), 1);

    first_socket.close(None).await.unwrap();
    second_socket.close(None).await.unwrap();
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

async fn connect(
    addr: SocketAddr,
    mounted: &Mounted,
    event_id: &str,
) -> tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>> {
    let (mut socket, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/_livecell"))
        .await
        .unwrap();
    let mut request = event(mounted, event_id, "connect");
    request["kind"] = json!("connect");
    request["calls"] = json!([]);
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            request.to_string().into(),
        ))
        .await
        .unwrap();
    let connected = message(&mut socket).await;
    assert_eq!(connected["event_id"], event_id);
    socket
}

fn event(mounted: &Mounted, event_id: &str, target: &str) -> Value {
    json!({
        "version": 1,
        "connection": mounted.connection,
        "page": mounted.page,
        "csrf": mounted.csrf,
        "revision": 0,
        "event_id": event_id,
        "kind": "event",
        "target": target,
        "payload": {},
        "updates": [],
        "calls": [{"method": target, "params": [], "metadata": {}}]
    })
}

async fn message(
    socket: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
) -> Value {
    let frame = socket.next().await.unwrap().unwrap();
    serde_json::from_str(frame.to_text().unwrap()).unwrap()
}

struct HttpResponse {
    status: u16,
    headers: String,
    body: String,
}

async fn get(addr: SocketAddr, path: &str, cookie: Option<&str>) -> HttpResponse {
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let cookie = cookie
        .map(|cookie| format!("Cookie: {cookie}\r\n"))
        .unwrap_or_default();
    let request =
        format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n{cookie}\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).await.unwrap();
    let response = String::from_utf8(response).unwrap();
    let (headers, body) = response.split_once("\r\n\r\n").unwrap();
    let status = headers
        .lines()
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    HttpResponse {
        status,
        headers: headers.to_string(),
        body: body.to_string(),
    }
}

fn response_header<'a>(headers: &'a str, name: &str) -> &'a str {
    headers
        .lines()
        .find_map(|line| {
            line.split_once(':')
                .filter(|(candidate, _)| candidate.eq_ignore_ascii_case(name))
                .map(|(_, value)| value.trim())
        })
        .unwrap()
}

fn attribute(html: &str, name: &str) -> String {
    let value = html.split_once(&format!("{name}=\"")).unwrap().1;
    value.split_once('"').unwrap().0.to_string()
}
