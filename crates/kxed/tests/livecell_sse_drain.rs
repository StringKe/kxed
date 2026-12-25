#![cfg(feature = "livecell")]

use kxed::App;
use kxed::config::ConfigLoader;
use kxed::plugins::livecell::{
    LiveComponent, LiveResult, LivecellPlugin, MountCtx, RenderCtx, RenderSsr, Viewer,
};
use kxed::testing::EVENT_LIMIT;
use std::time::{Duration, Instant};

/// 远低于测试配置的 5s http_drain，超过说明 SSE 没有主动收口而是等满排空窗口。
const SSE_DRAIN_UPPER_BOUND: Duration = Duration::from_secs(2);
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct HeartbeatPage;

impl LiveComponent for HeartbeatPage {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        ctx.subscribe("topic:drain-test");
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> impl RenderSsr {
        "drain-test"
    }
}

fn livecell_test_config() -> ConfigLoader {
    ConfigLoader::testing()
        .with_override("server.http.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.management.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.shutdown.drain_delay", "0s")
        .unwrap()
        .with_override("server.shutdown.http_drain", "5s")
        .unwrap()
        .with_override("server.shutdown.connection_drain", "5s")
        .unwrap()
        .with_override("livecell.forward.enabled", false)
        .unwrap()
}

async fn read_until(stream: &mut tokio::net::TcpStream, needle: &str) -> String {
    let mut buf = Vec::new();
    let mut tmp = [0_u8; 1024];
    tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            let n = stream.read(&mut tmp).await.expect("read from sse stream");
            assert!(n > 0, "unexpected EOF before {needle:?}");
            buf.extend_from_slice(&tmp[..n]);
            let text = String::from_utf8_lossy(&buf);
            if text.contains(needle) {
                return text.into_owned();
            }
        }
    })
    .await
    .expect("timeout waiting for initial livecell SSE frame")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn livecell_sse_http1_keepalive_closes_promptly_well_under_http_drain() {
    let livecell = LivecellPlugin::new()
        .page("/drain-test", || HeartbeatPage)
        .expect("register page");
    let runtime = livecell.runtime();

    let running = App::new()
        .without_logging()
        .config(livecell_test_config())
        .plugin(livecell)
        .start()
        .await
        .expect("start app with LivecellPlugin");

    let addr = running.http_addr();
    let mounted = runtime
        .mount("/drain-test", None, Viewer::anonymous())
        .await
        .expect("mount page");

    // 模拟 nginx / 浏览器在 HTTP/1.1 keep-alive 上建立的 /_livecell/stream SSE 长连接（不带 Connection: close）。
    let mut client = tokio::net::TcpStream::connect(addr)
        .await
        .expect("connect http");
    let req = format!(
        "GET /_livecell/stream HTTP/1.1\r\n\
         Host: {addr}\r\n\
         Connection: keep-alive\r\n\
         X-Livecell-Page: {}\r\n\
         X-Livecell-Connection: {}\r\n\
         X-Livecell-CSRF: {}\r\n\
         X-Livecell-Revision: {}\r\n\r\n",
        mounted.page, mounted.connection, mounted.csrf, mounted.revision
    );
    client.write_all(req.as_bytes()).await.expect("write req");

    let opening = read_until(&mut client, &mounted.page).await;
    assert!(opening.starts_with("HTTP/1.1 200"), "{opening}");
    assert!(
        opening.to_ascii_lowercase().contains("text/event-stream"),
        "{opening}"
    );

    let started = Instant::now();
    let shutdown = tokio::spawn(running.shutdown());

    // 客户端读到 kxed.drain 帧与 chunked EOF + 服务端 FIN 后正常关闭套接字。
    let mut rest = Vec::new();
    tokio::time::timeout(EVENT_LIMIT, client.read_to_end(&mut rest))
        .await
        .expect("livecell SSE stream must close promptly on HttpDrainSignal")
        .expect("read rest");
    drop(client);

    let rest_text = String::from_utf8_lossy(&rest);
    assert!(
        rest_text.contains("event: kxed.drain\nretry: 1000\ndata: draining\n\n"),
        "expected kxed.drain frame, got: {rest_text:?}"
    );

    shutdown
        .await
        .expect("shutdown join")
        .expect("shutdown must succeed cleanly");
    let elapsed = started.elapsed();
    assert!(
        elapsed < SSE_DRAIN_UPPER_BOUND,
        "shutdown with active /_livecell/stream must finish far below 5s http_drain, took {elapsed:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn livecell_sse_keepalive_pool_holding_socket_still_finishes_below_http_drain() {
    let livecell = LivecellPlugin::new()
        .page("/drain-test", || HeartbeatPage)
        .expect("register page");
    let runtime = livecell.runtime();

    let running = App::new()
        .without_logging()
        .config(livecell_test_config())
        .plugin(livecell)
        .start()
        .await
        .expect("start app with LivecellPlugin");

    let addr = running.http_addr();
    let mounted = runtime
        .mount("/drain-test", None, Viewer::anonymous())
        .await
        .expect("mount page");

    let mut client = tokio::net::TcpStream::connect(addr)
        .await
        .expect("connect http");
    let req = format!(
        "GET /_livecell/stream HTTP/1.1\r\n\
         Host: {addr}\r\n\
         Connection: keep-alive\r\n\
         X-Livecell-Page: {}\r\n\
         X-Livecell-Connection: {}\r\n\
         X-Livecell-CSRF: {}\r\n\
         X-Livecell-Revision: {}\r\n\r\n",
        mounted.page, mounted.connection, mounted.csrf, mounted.revision
    );
    client.write_all(req.as_bytes()).await.expect("write req");
    let _ = read_until(&mut client, &mounted.page).await;

    let started = Instant::now();
    let shutdown = tokio::spawn(running.shutdown());

    // 模拟上游反代收到 kxed.drain 与服务端 FIN，但未主动关闭对端 TCP 套接字的场景：
    // 服务端必须主动结束响应并关连接，绝不能卡满 5s http_drain。
    let mut rest = Vec::new();
    tokio::time::timeout(EVENT_LIMIT, client.read_to_end(&mut rest))
        .await
        .expect("server must close write side promptly")
        .expect("read rest");
    let rest_text = String::from_utf8_lossy(&rest);
    assert!(
        rest_text.contains("event: kxed.drain\nretry: 1000\ndata: draining\n\n"),
        "expected kxed.drain frame, got: {rest_text:?}"
    );

    // 故意保持 client 未 drop，直到 shutdown 返回。
    shutdown
        .await
        .expect("shutdown join")
        .expect("shutdown must succeed cleanly");
    let elapsed = started.elapsed();
    drop(client);
    assert!(
        elapsed < SSE_DRAIN_UPPER_BOUND,
        "shutdown even when peer holds socket after FIN must finish far below 5s http_drain, took {elapsed:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn livecell_sse_reqwest_pooled_client_drains_promptly() {
    let livecell = LivecellPlugin::new()
        .page("/drain-test", || HeartbeatPage)
        .expect("register page");
    let runtime = livecell.runtime();

    let running = App::new()
        .without_logging()
        .config(livecell_test_config())
        .plugin(livecell)
        .start()
        .await
        .expect("start app with LivecellPlugin");

    let addr = running.http_addr();
    let mounted = runtime
        .mount("/drain-test", None, Viewer::anonymous())
        .await
        .expect("mount page");

    let client = reqwest::Client::builder()
        .no_proxy()
        .http1_only()
        .build()
        .expect("reqwest client");
    let mut response = client
        .get(format!("http://{addr}/_livecell/stream"))
        .header("X-Livecell-Page", &mounted.page)
        .header("X-Livecell-Connection", &mounted.connection)
        .header("X-Livecell-CSRF", &mounted.csrf)
        .header("X-Livecell-Revision", mounted.revision.to_string())
        .send()
        .await
        .expect("connect livecell stream");
    assert_eq!(response.status(), reqwest::StatusCode::OK);

    let first = tokio::time::timeout(EVENT_LIMIT, response.chunk())
        .await
        .expect("initial frame timeout")
        .expect("initial frame ok")
        .expect("initial frame bytes");
    let first_text = String::from_utf8_lossy(&first);
    assert!(first_text.contains(&mounted.page), "{first_text}");

    let started = Instant::now();
    let shutdown = tokio::spawn(running.shutdown());

    let mut tail = String::new();
    tokio::time::timeout(EVENT_LIMIT, async {
        while let Some(chunk) = response.chunk().await.expect("tail chunk") {
            tail.push_str(&String::from_utf8_lossy(&chunk));
        }
    })
    .await
    .expect("reqwest SSE stream must finish promptly on drain");
    assert!(
        tail.contains("event: kxed.drain\nretry: 1000\ndata: draining\n\n"),
        "expected kxed.drain frame, got: {tail:?}"
    );

    shutdown
        .await
        .expect("shutdown join")
        .expect("shutdown clean");
    let elapsed = started.elapsed();
    assert!(
        elapsed < SSE_DRAIN_UPPER_BOUND,
        "reqwest HTTP/1.1 SSE drain must finish well under 5s http_drain, took {elapsed:?}"
    );
}
