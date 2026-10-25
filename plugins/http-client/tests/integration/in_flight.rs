//! `http_client.max_in_flight` 限制本进程同时在途的出站请求：名额占满时后来的请求在本次尝试的期限内等，
//! 等不到返回没有发出的 `Busy`（503 `http_client_busy`），名额在回包读完后归还。

use crate::serve;
use axum::routing::get;
use axum::Router;
use kxed_core::testing::EVENT_LIMIT;
use kxed_core::{AppErr, CallFailure, FailureClass};
use kxed_plugin_http_client::{HttpClient, HttpClientConfig, HttpClientError, MAX_RESPONSE_BYTES};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{mpsc, Notify};

/// 第二个请求等名额的期限；第一个请求在测试放行之前一直占着名额。
const WAIT: Duration = Duration::from_millis(300);
const GENEROUS: Duration = Duration::from_secs(10);

#[tokio::test]
async fn a_full_client_reports_busy_without_sending_and_frees_the_slot_after_the_reply() {
    let release = Arc::new(Notify::new());
    let (arrived, mut arrivals) = mpsc::unbounded_channel();
    let gate = release.clone();
    let base = serve(Router::new().route(
        "/slow",
        get(move || {
            let gate = gate.clone();
            let arrived = arrived.clone();
            async move {
                let _ = arrived.send(());
                gate.notified().await;
                "done"
            }
        }),
    ))
    .await;
    let http = HttpClient::new(
        &HttpClientConfig::default()
            .with_timeout(GENEROUS)
            .with_connect_timeout(GENEROUS)
            .with_max_in_flight(1),
    )
    .unwrap();

    let first = tokio::spawn({
        let http = http.clone();
        let url = format!("{base}/slow");
        async move { http.get(&url).receive_text().await }
    });
    arrivals
        .recv()
        .await
        .expect("the first request reaches the upstream");

    let error = http
        .get(&format!("{base}/slow"))
        .timeout(WAIT)
        .send()
        .await
        .unwrap_err();
    assert!(matches!(error, HttpClientError::Busy { .. }), "{error}");
    assert_eq!(
        (error.class(), error.may_have_executed()),
        (FailureClass::NotExecuted, false)
    );
    assert!(
        arrivals.try_recv().is_err(),
        "the busy request was not sent"
    );
    let app = AppErr::from(error);
    assert_eq!(
        (app.status().as_u16(), app.code()),
        (503, Some("http_client_busy"))
    );

    release.notify_one();
    assert_eq!(first.await.unwrap().unwrap(), "done");
    let third = tokio::spawn({
        let http = http.clone();
        let url = format!("{base}/slow");
        async move { http.get(&url).receive_text().await }
    });
    arrivals.recv().await.expect("the slot is free again");
    release.notify_one();
    assert_eq!(third.await.unwrap().unwrap(), "done");
}

/// 回包头声明 `MAX_RESPONSE_BYTES`、正文停在半途的上游，测试放行后才写完正文。
async fn stalled_upstream(release: Arc<Notify>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = [0_u8; 4096];
        let _ = socket.read(&mut request).await.unwrap();
        let head = format!("HTTP/1.1 200 OK\r\ncontent-length: {MAX_RESPONSE_BYTES}\r\n\r\n");
        socket.write_all(head.as_bytes()).await.unwrap();
        socket.write_all(b"x").await.unwrap();
        release.notified().await;
        let rest = vec![b'x'; MAX_RESPONSE_BYTES - 1];
        socket.write_all(&rest).await.unwrap();
    });
    format!("http://{address}/big")
}

/// `http_client.max_in_flight_response_bytes` 是正在读入的回包字节合计上限：预算被一个读到一半的大回包占满时，
/// 其他回包在本次尝试的期限内等预算，等不到是读回包超时（504 `http_client_timeout`）；大回包读完后预算归还。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn responses_wait_for_the_process_response_budget() {
    let release = Arc::new(Notify::new());
    let big = stalled_upstream(release.clone()).await;
    let base = serve(Router::new().route("/small", get(|| async { "ok" }))).await;
    let http = HttpClient::new(
        &HttpClientConfig::default()
            .with_timeout(GENEROUS)
            .with_connect_timeout(GENEROUS)
            .with_max_in_flight_response_bytes(MAX_RESPONSE_BYTES),
    )
    .unwrap();
    let first = tokio::spawn({
        let http = http.clone();
        async move { http.get(&big).send().await }
    });

    // 大回包取到预算之前，小回包照常读完；取到之后，小回包等不到预算。
    let small = format!("{base}/small");
    let error = tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            match http.get(&small).timeout(WAIT).send().await {
                Ok(_) => tokio::time::sleep(Duration::from_millis(10)).await,
                Err(error) => break error,
            }
        }
    })
    .await
    .expect("the stalled response never took the budget");
    assert!(matches!(error, HttpClientError::Timeout { .. }), "{error}");
    let app = AppErr::from(error);
    assert_eq!(
        (app.status().as_u16(), app.code()),
        (504, Some("http_client_timeout"))
    );

    release.notify_one();
    let whole = first.await.unwrap().unwrap();
    assert_eq!(whole.bytes().len(), MAX_RESPONSE_BYTES);
    assert_eq!(http.get(&small).receive_text().await.unwrap(), "ok");
}
