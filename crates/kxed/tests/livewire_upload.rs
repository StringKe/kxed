#![cfg(feature = "livewire")]

use kxed::plugins::livewire::{
    ComponentEvent, ComponentFuture, EventContext, Html, LiveComponent, LivewirePlugin,
    RenderContext, UploadHandler, UploadedFile,
};
use kxed::{App, RuntimeConfig};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct UploadPage;

impl LiveComponent for UploadPage {
    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::text("upload")
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn raw_upload_route_authenticates_and_decodes_metadata() {
    let received = Arc::new(Mutex::new(None));
    let handler_received = received.clone();
    let plugin = LivewirePlugin::new()
        .upload_handler(UploadHandler::new(move |request| {
            let received = handler_received.clone();
            async move {
                *received.lock().unwrap() =
                    Some((request.field, request.name.clone(), request.bytes.clone()));
                Ok(UploadedFile {
                    token: "blob:avatar".to_string(),
                    name: request.name,
                    content_type: request.content_type,
                    size: request.bytes.len() as u64,
                })
            }
        }))
        .page("/upload", || UploadPage)
        .unwrap();
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().unwrap())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .plugin(plugin)
        .start()
        .await
        .unwrap();
    let page = request(
        running.http,
        "GET /upload HTTP/1.1\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
    )
    .await;
    assert_eq!(page.status, 200);
    let page_id = attribute(&page.body, "data-livewire-page");
    let connection = attribute(&page.body, "data-livewire-connection");
    let csrf = attribute(&page.body, "data-livewire-csrf");
    let body = "bytes";
    let upload = request(
        running.http,
        &format!("POST /_livewire/upload HTTP/1.1\r\nContent-Type: application/octet-stream\r\nX-Kxed-Page: {page_id}\r\nX-Kxed-Connection: {connection}\r\nX-Kxed-Csrf: {csrf}\r\nX-Kxed-Revision: 0\r\nX-Kxed-Upload-Field: field%3Aavatar\r\nX-Kxed-Upload-Name: %E5%A4%B4%E5%83%8F.png\r\nX-Kxed-Upload-Type: image%2Fpng\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len()),
    )
    .await;
    assert_eq!(upload.status, 200, "{}", upload.body);
    assert!(upload.body.contains("\"token\":\"blob:avatar\""));
    assert_eq!(
        *received.lock().unwrap(),
        Some((
            "field:avatar".to_string(),
            "头像.png".to_string(),
            b"bytes".to_vec()
        ))
    );
    running.shutdown().await.unwrap();
}

struct Response {
    status: u16,
    body: String,
}

async fn request(addr: SocketAddr, request: &str) -> Response {
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let request = request.replacen("HTTP/1.1\r\n", &format!("HTTP/1.1\r\nHost: {addr}\r\n"), 1);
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
    Response {
        status,
        body: body.to_string(),
    }
}

fn attribute<'a>(html: &'a str, name: &str) -> &'a str {
    let marker = format!("{name}=\"");
    let value = html.split_once(&marker).unwrap().1;
    value.split_once('"').unwrap().0
}
