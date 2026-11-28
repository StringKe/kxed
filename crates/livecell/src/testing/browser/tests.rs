//! 真实 Chrome 上的驱动行为：被取消的跳转（204 响应）不让下一步一直等到期限。

use super::LiveBrowser;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const START: &str = r#"<!doctype html><html><body><p>Start</p><a href="/nothing">Nothing</a> <a href="/next">Next</a></body></html>"#;
const NEXT: &str = "<!doctype html><html><body><p>Arrived</p></body></html>";

/// 按请求路径回固定内容：`/nothing` 是 204，`/next` 是目标页，其余是起始页。
async fn serve() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            tokio::spawn(answer(stream));
        }
    });
    format!("http://{address}")
}

async fn answer(mut stream: TcpStream) {
    let mut request = Vec::new();
    let mut buffer = [0; 1024];
    while !request.windows(4).any(|window| window == b"\r\n\r\n") {
        match stream.read(&mut buffer).await {
            Ok(0) | Err(_) => return,
            Ok(read) => request.extend_from_slice(&buffer[..read]),
        }
    }
    let request = String::from_utf8_lossy(&request);
    let path = request.split_whitespace().nth(1).unwrap_or("/");
    let response = match path {
        "/nothing" => "HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n".to_owned(),
        "/favicon.ico" => {
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_owned()
        }
        _ => {
            let body = if path == "/next" { NEXT } else { START };
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
        }
    };
    let _ = stream.write_all(response.as_bytes()).await;
    let _ = stream.shutdown().await;
}

/// 点击回 204 的链接时 Chrome 已派发 `beforeunload`，跳转随后被取消、文档留在原页；下一步照常在这一页上执行。
#[tokio::test]
async fn a_click_whose_navigation_is_cancelled_lets_the_next_step_run() {
    let base = serve().await;
    let mut browser = LiveBrowser::launch(base).await;
    browser.visit("/").await.assert_see("Start").await;
    browser.click("Nothing").await;
    browser.click("Next").await;
    browser
        .assert_path("/next")
        .await
        .assert_see("Arrived")
        .await;
    browser.close().await;
}
