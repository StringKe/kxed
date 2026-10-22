//! SSE 与流式 gRPC 按来源计入 `server.connections.max_per_source`：同一来源超额的长响应得到 429 或
//! RESOURCE_EXHAUSTED，它持有的长响应占不满 `server.http.max_in_flight`，名额随流结束归还。
//! 注册 SecurityPlugin 且信任转发头时，来源是 Security 还原的客户端地址。

use super::transport_limits::{http_get, metric, transport_config};
use futures_util::stream;
use kxed::http::sse::{Event as SseEvent, KeepAlive, Sse};
use kxed::prelude::*;
use kxed::serde_json::json;
use kxed_core::testing::EVENT_LIMIT;
use std::convert::Infallible;
use std::time::Duration;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_source_cannot_hold_more_event_streams_than_its_quota() {
    let running = App::new()
        .config(transport_config(&[
            ("server.connections.max_per_source", json!(2)),
            ("server.connections.exempt_sources", json!([])),
            ("server.http.max_in_flight", json!(4)),
        ]))
        .routes(|router| {
            router.get("/events", |ctx: AppCtx| async move {
                Sse::new(&ctx, stream::pending::<Result<SseEvent, Infallible>>())
                    .keep_alive(KeepAlive::new().interval(Duration::from_millis(50)))
            });
            router.get("/ping", || async { "pong" });
        })
        .start()
        .await
        .expect("start");
    let client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client");
    let url = format!("http://{}/events", running.http_addr());
    let mut open = Vec::new();
    for _ in 0..2 {
        let response = client.get(&url).send().await.expect("open a stream");
        assert_eq!(response.status(), 200);
        open.push(response);
    }

    let refused = client.get(&url).send().await.expect("refused stream");
    assert_eq!(refused.status(), 429);
    assert_eq!(refused.headers()["retry-after"].to_str().unwrap(), "1");
    let body = refused.text().await.expect("rejection body");
    assert!(body.contains("\"source_busy\""), "{body}");
    let ping = http_get(running.http, "/ping", "").await;
    assert!(
        ping.starts_with("HTTP/1.1 200"),
        "the request budget is not exhausted: {ping}"
    );
    assert_eq!(metric(running.http, "kxed_connection_in_flight").await, 2);
    assert_eq!(
        metric(
            running.http,
            "kxed_connection_admission_reject_total{protocol=\"sse\",reason=\"source_busy\"}"
        )
        .await,
        1
    );

    drop(open);
    tokio::time::timeout(EVENT_LIMIT, async {
        while client.get(&url).send().await.expect("reopen").status() != 200 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("closed streams return their quota");
    running.shutdown().await.expect("shutdown");
}

/// 准入层在 Security 之前判定，来源与 Security 还原的 `ClientIp` 同一结论：同一代理后的两个客户端各占一份配额。
#[cfg(feature = "security")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn clients_behind_a_trusted_proxy_hold_their_own_event_stream_quota() {
    let running = App::new()
        .config(transport_config(&[
            ("security.trusted_proxy.policy", json!("forwarded_headers")),
            ("security.trusted_proxy.cidrs", json!(["127.0.0.0/8"])),
            ("server.connections.max_per_source", json!(1)),
            ("server.connections.exempt_sources", json!([])),
        ]))
        .plugin(kxed::plugins::security::SecurityPlugin::new())
        .routes(|router| {
            router.get("/events", |ctx: AppCtx| async move {
                Sse::new(&ctx, stream::pending::<Result<SseEvent, Infallible>>())
                    .keep_alive(KeepAlive::new().interval(Duration::from_millis(50)))
            });
        })
        .start()
        .await
        .expect("start");
    let client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client");
    let url = format!("http://{}/events", running.http_addr());
    let open = |forwarded_for: &'static str| {
        client
            .get(&url)
            .header("x-forwarded-for", forwarded_for)
            .send()
    };
    let first = open("203.0.113.7").await.expect("first client");
    assert_eq!(first.status(), 200);
    let second = open("198.51.100.4").await.expect("second client");
    assert_eq!(second.status(), 200, "another client keeps its own quota");
    let refused = open("6.6.6.6, 203.0.113.7").await.expect("refused stream");
    assert_eq!(refused.status(), 429, "the first client is over its quota");
    let body = refused.text().await.expect("rejection body");
    assert!(body.contains("\"source_busy\""), "{body}");
    drop((first, second));
    running.shutdown().await.expect("shutdown");
}

#[cfg(feature = "http2")]
mod grpc {
    use super::super::grpc_codec::Raw;
    use super::*;
    use axum::http::uri::PathAndQuery;
    use bytes::Bytes;
    use futures_util::{Stream, StreamExt};
    use std::future::Future;
    use std::pin::Pin;
    use tonic::server::StreamingService;
    use tonic::{Code, Request, Response, Status, Streaming};

    const ECHO: &str = "/kxed.test.Bytes/Echo";

    type Echoed = Pin<Box<dyn Stream<Item = Result<Bytes, Status>> + Send>>;

    struct Echo;

    impl StreamingService<Bytes> for Echo {
        type Response = Bytes;
        type ResponseStream = Echoed;
        type Future = Pin<Box<dyn Future<Output = Result<Response<Echoed>, Status>> + Send>>;

        fn call(&mut self, request: Request<Streaming<Bytes>>) -> Self::Future {
            Box::pin(async move { Ok(Response::new(Box::pin(request.into_inner()) as Echoed)) })
        }
    }

    async fn open_stream(
        grpc: &tonic::client::Grpc<tonic::transport::Channel>,
    ) -> Result<Response<Streaming<Bytes>>, Status> {
        let mut grpc = grpc.clone();
        grpc.ready().await.expect("ready");
        let messages = stream::once(async { Bytes::from_static(b"ping") }).chain(stream::pending());
        grpc.streaming(Request::new(messages), PathAndQuery::from_static(ECHO), Raw)
            .await
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn one_source_cannot_hold_more_grpc_streams_than_its_quota() {
        let running = App::new()
            .config(transport_config(&[
                ("server.http.h2.enabled", json!(true)),
                ("server.http.h2.h2c", json!(true)),
                ("server.http.grpc.streaming", json!(true)),
                ("server.connections.max_per_source", json!(1)),
                ("server.connections.exempt_sources", json!([])),
            ]))
            .routes(|router| {
                router.post(ECHO, |request: axum::extract::Request| async move {
                    let response = tonic::server::Grpc::new(Raw).streaming(Echo, request).await;
                    response.map(axum::body::Body::new)
                });
            })
            .start()
            .await
            .expect("start");
        let channel =
            tonic::transport::Endpoint::from_shared(format!("http://{}", running.http_addr()))
                .expect("endpoint")
                .connect()
                .await
                .expect("connect");
        let grpc = tonic::client::Grpc::new(channel);
        let held = open_stream(&grpc).await.expect("first stream");
        let mut echoed = held.into_inner();
        let first = echoed.message().await.expect("first echo");
        assert_eq!(first.as_deref(), Some(&b"ping"[..]));

        let refused = open_stream(&grpc)
            .await
            .expect_err("the source is over its quota");
        assert_eq!(refused.code(), Code::ResourceExhausted, "{refused:?}");
        let series =
            "kxed_connection_admission_reject_total{protocol=\"grpc_stream\",reason=\"source_busy\"}";
        assert_eq!(metric(running.http, series).await, 1);

        drop(echoed);
        tokio::time::timeout(EVENT_LIMIT, async {
            while open_stream(&grpc).await.is_err() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("a finished stream returns its quota");
        running.shutdown().await.expect("shutdown");
    }
}
