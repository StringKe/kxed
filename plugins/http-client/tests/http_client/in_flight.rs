//! `http_client.max_in_flight` 限制本进程同时在途的出站请求：名额占满时后来的请求在本次尝试的期限内等，
//! 等不到返回没有发出的 `Busy`（503 `outbound_busy`），名额在回包读完后归还。

use crate::serve;
use axum::routing::get;
use axum::Router;
use kxed_core::{AppErr, CallFailure, FailureClass};
use kxed_plugin_http_client::{HttpClient, HttpClientSettings, OutboundErr};
use std::sync::Arc;
use std::time::Duration;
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
    let http = HttpClient::new(&HttpClientSettings {
        timeout: GENEROUS,
        connect_timeout: GENEROUS,
        max_in_flight: 1,
        ..HttpClientSettings::default()
    })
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
    assert!(matches!(error, OutboundErr::Busy { .. }), "{error}");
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
        (503, Some("outbound_busy"))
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
