use kxed::plugins::livecell::{
    ComponentEvent, EventContext, Html, LiveComponent, LiveResult, LivecellPlugin, RenderContext,
    UploadHandler, UploadedFile,
};
use kxed::App;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct UploadPage;

impl LiveComponent for UploadPage {
    async fn event(
        &mut self,
        _event: ComponentEvent,
        _context: &mut EventContext<'_>,
    ) -> LiveResult {
        Ok(())
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::text("upload")
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn raw_upload_route_authenticates_and_decodes_metadata() {
    let received = Arc::new(Mutex::new(None));
    let handler_received = received.clone();
    let plugin = LivecellPlugin::new()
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
        .config(crate::ephemeral::config())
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
    let page_id = attribute(&page.body, "data-livecell-page");
    let connection = attribute(&page.body, "data-livecell-connection");
    let csrf = attribute(&page.body, "data-livecell-csrf");
    let body = "bytes";
    let upload = request(
        running.http,
        &format!("POST /_livecell/upload HTTP/1.1\r\nContent-Type: application/octet-stream\r\nX-Kxed-Page: {page_id}\r\nX-Kxed-Connection: {connection}\r\nX-Kxed-Csrf: {csrf}\r\nX-Kxed-Revision: 0\r\nX-Kxed-Upload-Field: field%3Aavatar\r\nX-Kxed-Upload-Name: %E5%A4%B4%E5%83%8F.png\r\nX-Kxed-Upload-Type: image%2Fpng\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len()),
    )
    .await;
    assert_eq!(upload.status, 200, "{}", upload.body);
    assert!(upload.body.contains("\"token\":\"blob:avatar\""));
    assert!(
        upload.body.contains("\"content_type\":\"text/plain\""),
        "申报 image/png 的文本内容交给 handler 时按内容判定: {}",
        upload.body
    );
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

/// 凭据是假的、只申报一个巨大的 Content-Length：这类请求必须在读 body 之前
/// 就被判掉，handler 一次都不能跑。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_forged_upload_is_rejected_before_the_body_is_read() {
    let calls = Arc::new(AtomicUsize::new(0));
    let handler_calls = calls.clone();
    let plugin = LivecellPlugin::new()
        .upload_handler(UploadHandler::new(move |request| {
            let calls = handler_calls.clone();
            async move {
                calls.fetch_add(1, Ordering::AcqRel);
                Ok(UploadedFile {
                    token: "blob".to_string(),
                    name: request.name,
                    content_type: request.content_type,
                    size: request.bytes.len() as u64,
                })
            }
        }))
        .page("/upload", || UploadPage)
        .unwrap();
    let running = App::new()
        .config(crate::ephemeral::config())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .plugin(plugin)
        .start()
        .await
        .unwrap();

    // 申报 2 MiB + 1：超过 max_upload_bytes，读一个字节都不该发生。
    let oversized = request(
        running.http,
        &upload_headers("0123456789abcdef0123456789abcdef", 2 * 1024 * 1024 + 1),
    )
    .await;
    assert_eq!(oversized.status, 413, "{}", oversized.body);

    // 缺 Content-Length 的分块上传没有可在读之前判断的容量事实。
    let chunked = request(
        running.http,
        "POST /_livecell/upload HTTP/1.1\r\nX-Kxed-Page: 0123456789abcdef0123456789abcdef\r\nX-Kxed-Connection: c\r\nX-Kxed-Csrf: s\r\nX-Kxed-Revision: 0\r\nX-Kxed-Upload-Field: field%3Aavatar\r\nX-Kxed-Upload-Name: a.png\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n0\r\n\r\n",
    )
    .await;
    assert_eq!(chunked.status, 411, "{}", chunked.body);

    // 凭据是假的：归址与凭据校验先于读 body，handler 不该被调用。
    let forged = request(
        running.http,
        &format!(
            "{}{}",
            upload_headers("0123456789abcdef0123456789abcdef", 5),
            "bytes"
        ),
    )
    .await;
    assert_eq!(forged.status, 404, "{}", forged.body);
    assert_eq!(calls.load(Ordering::Acquire), 0, "handler must never run");
    running.shutdown().await.unwrap();
}

/// handler 看到的字节数必须与申报值一致，否则按申报做出的容量与凭据判断被实传绕过。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_handler_only_ever_sees_the_declared_number_of_bytes() {
    let calls = Arc::new(AtomicUsize::new(0));
    let handler_calls = calls.clone();
    let plugin = LivecellPlugin::new()
        .upload_handler(UploadHandler::new(move |request| {
            let calls = handler_calls.clone();
            async move {
                calls.fetch_add(1, Ordering::AcqRel);
                Ok(UploadedFile {
                    token: "blob".to_string(),
                    name: request.name,
                    content_type: request.content_type,
                    size: request.bytes.len() as u64,
                })
            }
        }))
        .page("/upload", || UploadPage)
        .unwrap();
    let running = App::new()
        .config(crate::ephemeral::config())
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
    let page_id = attribute(&page.body, "data-livecell-page").to_string();
    let connection = attribute(&page.body, "data-livecell-connection").to_string();
    let csrf = attribute(&page.body, "data-livecell-csrf").to_string();

    let response = request(
        running.http,
        &format!("POST /_livecell/upload HTTP/1.1\r\nContent-Type: application/octet-stream\r\nX-Kxed-Page: {page_id}\r\nX-Kxed-Connection: {connection}\r\nX-Kxed-Csrf: {csrf}\r\nX-Kxed-Revision: 0\r\nX-Kxed-Upload-Field: field%3Aavatar\r\nX-Kxed-Upload-Name: a.png\r\nConnection: close\r\nContent-Length: 4\r\n\r\nlonger-than-declared"),
    )
    .await;
    assert_eq!(response.status, 200, "{}", response.body);
    assert!(
        response.body.contains("\"size\":4"),
        "多传的字节只能被 HTTP 分帧丢弃，绝不能进入 handler: {}",
        response.body
    );
    assert_eq!(calls.load(Ordering::Acquire), 1, "handler ran once");
    running.shutdown().await.unwrap();
}

fn upload_headers(page: &str, declared: usize) -> String {
    format!("POST /_livecell/upload HTTP/1.1\r\nContent-Type: application/octet-stream\r\nX-Kxed-Page: {page}\r\nX-Kxed-Connection: c\r\nX-Kxed-Csrf: s\r\nX-Kxed-Revision: 0\r\nX-Kxed-Upload-Field: field%3Aavatar\r\nX-Kxed-Upload-Name: a.png\r\nConnection: close\r\nContent-Length: {declared}\r\n\r\n")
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
