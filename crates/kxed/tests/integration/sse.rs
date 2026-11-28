//! `kxed::http::sse::Sse`：事件流按 `text/event-stream` 发出，停机时先发 drain 帧再正常结束，停机不记退出错误。

use futures_util::{stream, StreamExt};
use kxed::http::sse::{Event as SseEvent, KeepAlive, Sse, DRAIN_EVENT};
use kxed::prelude::*;
use std::convert::Infallible;
use std::time::Duration;

use kxed_core::testing::EVENT_LIMIT as LIMIT;

fn app() -> App {
    App::new()
        .config(crate::ephemeral::config())
        .routes(|router| {
            router.get("/events", |ctx: AppCtx| async move {
                let first = stream::iter([Ok::<_, Infallible>(SseEvent::default().data("hello"))]);
                Sse::new(&ctx, first.chain(stream::pending()))
                    .keep_alive(KeepAlive::new().interval(Duration::from_millis(50)))
            });
        })
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client")
}

/// 读到 `needle` 出现或响应结束为止，返回读到的全部文本。
async fn read_until(response: &mut reqwest::Response, needle: Option<&str>) -> String {
    let mut text = String::new();
    tokio::time::timeout(LIMIT, async {
        while let Some(chunk) = response.chunk().await.expect("read chunk") {
            text.push_str(&String::from_utf8_lossy(&chunk));
            if needle.is_some_and(|needle| text.contains(needle)) {
                return;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("stream did not reach {needle:?}: {text}"));
    text
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stream_ends_with_a_drain_frame_and_shutdown_stays_clean() {
    let running = app().start().await.expect("start");
    let mut response = client()
        .get(format!("http://{}/events", running.http_addr()))
        .send()
        .await
        .expect("connect");
    assert_eq!(
        response.headers()["content-type"].to_str().unwrap(),
        "text/event-stream"
    );
    let opened = read_until(&mut response, Some("\n:")).await;
    assert!(opened.contains("data: hello\n"), "{opened}");

    let shutdown = tokio::spawn(running.shutdown());
    let closing = read_until(&mut response, None).await;
    assert!(
        closing.contains(&format!("event: {DRAIN_EVENT}\n")),
        "{closing}"
    );
    assert!(closing.contains("retry: 1000\n"), "{closing}");
    shutdown
        .await
        .expect("shutdown task")
        .expect("an SSE stream that ends on drain is not an exit error");
}
