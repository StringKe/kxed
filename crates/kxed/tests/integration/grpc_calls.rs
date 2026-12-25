//! SPEC 的 gRPC 接入方式：tonic `server::Grpc` 的 handler 或 `kxed::grpc::GrpcRoutes` 经 `App::http_router` 与业务路由共用 h2c 端口；
//! unary、服务端流与双向流在流式开关两种取值下均可用。单条消息超限时，流式模式回 `RESOURCE_EXHAUSTED`，非流式模式按整包请求体回不带 `grpc-status` 的 HTTP 413。

use super::grpc_codec::Raw;
use bytes::Bytes;
use futures_util::{Stream, StreamExt, stream};
use kxed::app::Running;
use kxed::http::router::post;
use kxed::http::uri::PathAndQuery;
use kxed::prelude::*;
use std::future::Future;
use std::pin::Pin;
use tonic::server::{ServerStreamingService, StreamingService, UnaryService};
use tonic::{Code, Request, Response, Status, Streaming};

const UPPER: &str = "/kxed.test.Calls/Upper";
const COUNTDOWN: &str = "/kxed.test.Calls/Countdown";
const ECHO: &str = "/kxed.test.Calls/Echo";
const MESSAGE_LIMIT: usize = 1024;

type Reply<T> = Pin<Box<dyn Future<Output = Result<Response<T>, Status>> + Send>>;
type Replies = Pin<Box<dyn Stream<Item = Result<Bytes, Status>> + Send>>;

/// 回复请求的 ASCII 大写形式。
struct Upper;

impl UnaryService<Bytes> for Upper {
    type Response = Bytes;
    type Future = Reply<Bytes>;

    fn call(&mut self, request: Request<Bytes>) -> Self::Future {
        let upper = Bytes::from(request.into_inner().to_ascii_uppercase());
        Box::pin(async move { Ok(Response::new(upper)) })
    }
}

/// 请求为单字节 `n`，依次回复 `n`、`n - 1` 直至 `1` 共 `n` 条单字节消息。
struct Countdown;

impl ServerStreamingService<Bytes> for Countdown {
    type Response = Bytes;
    type ResponseStream = Replies;
    type Future = Reply<Replies>;

    fn call(&mut self, request: Request<Bytes>) -> Self::Future {
        let start = request.into_inner().first().copied().unwrap_or(0);
        let replies = stream::iter((1..=start).rev().map(|n| Ok(Bytes::from(vec![n]))));
        Box::pin(async move { Ok(Response::new(Box::pin(replies) as Replies)) })
    }
}

struct Echo;

impl StreamingService<Bytes> for Echo {
    type Response = Bytes;
    type ResponseStream = Replies;
    type Future = Reply<Replies>;

    fn call(&mut self, request: Request<Streaming<Bytes>>) -> Self::Future {
        Box::pin(async move { Ok(Response::new(Box::pin(request.into_inner()) as Replies)) })
    }
}

fn grpc_router() -> kxed::http::CoreRouter {
    kxed::http::CoreRouter::new()
        .route(
            UPPER,
            post(|request: kxed::http::Request| async move {
                let response = tonic::server::Grpc::new(Raw).unary(Upper, request).await;
                response.map(kxed::http::Body::new)
            }),
        )
        .route(
            COUNTDOWN,
            post(|request: kxed::http::Request| async move {
                let response = tonic::server::Grpc::new(Raw)
                    .server_streaming(Countdown, request)
                    .await;
                response.map(kxed::http::Body::new)
            }),
        )
        .route(
            ECHO,
            post(|request: kxed::http::Request| async move {
                let response = tonic::server::Grpc::new(Raw).streaming(Echo, request).await;
                response.map(kxed::http::Body::new)
            }),
        )
}

const ROUTED_UPPER: &str = "/kxed.test.Routed/Upper";

/// 经 tonic `Routes` 注册的服务：生成代码的 server 类型同样实现 `NamedService` 与 `Service`。
#[derive(Clone)]
struct Routed;

impl tonic::server::NamedService for Routed {
    const NAME: &'static str = "kxed.test.Routed";
}

impl tower_service::Service<kxed::http::Request<tonic::body::Body>> for Routed {
    type Response = kxed::http::Response<tonic::body::Body>;
    type Error = std::convert::Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

    fn poll_ready(
        &mut self,
        _: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), Self::Error>> {
        std::task::Poll::Ready(Ok(()))
    }

    fn call(&mut self, request: kxed::http::Request<tonic::body::Body>) -> Self::Future {
        Box::pin(async move { Ok(tonic::server::Grpc::new(Raw).unary(Upper, request).await) })
    }
}

fn app(streaming: bool) -> App {
    app_with(streaming, grpc_router())
}

fn app_with(streaming: bool, grpc: kxed::http::CoreRouter) -> App {
    let mut loader = ConfigLoader::testing();
    for (path, value) in [
        ("fabric.cluster.bind", "127.0.0.1:0"),
        ("fabric.gossip.bind", "127.0.0.1:0"),
        ("server.http.bind", "127.0.0.1:0"),
        ("server.tcp.bind", "127.0.0.1:0"),
        ("server.udp.bind", "127.0.0.1:0"),
        ("tasks.storage.url", "sqlite::memory:"),
        ("server.http.h2.enabled", "true"),
        ("server.http.h2.h2c", "true"),
    ] {
        loader = loader.with_override(path, value).expect("override");
    }
    let loader = loader
        .with_override("server.http.grpc.streaming", streaming)
        .and_then(|loader| {
            loader.with_override("server.http.grpc.max_message_bytes", MESSAGE_LIMIT)
        })
        .expect("override");
    App::new()
        .config(loader)
        .routes(|router| {
            router.get("/plain", || async { "plain" });
        })
        .http_router(grpc)
}

async fn client(running: &Running) -> tonic::client::Grpc<tonic::transport::Channel> {
    let channel =
        tonic::transport::Endpoint::from_shared(format!("http://{}", running.http_addr()))
            .expect("endpoint")
            .connect()
            .await
            .expect("connect");
    tonic::client::Grpc::new(channel)
}

async fn upper(
    grpc: &mut tonic::client::Grpc<tonic::transport::Channel>,
    message: Bytes,
) -> Result<Bytes, Status> {
    grpc.ready().await.expect("ready");
    let reply = grpc
        .unary(Request::new(message), PathAndQuery::from_static(UPPER), Raw)
        .await?;
    Ok(reply.into_inner())
}

/// 三种调用类型各走一遍，并确认 gRPC 路由与普通 HTTP 路由在同一端口上共存。
async fn every_call_type_round_trips(grpc: &mut tonic::client::Grpc<tonic::transport::Channel>) {
    assert_eq!(
        upper(grpc, Bytes::from_static(b"kxed"))
            .await
            .expect("unary"),
        Bytes::from_static(b"KXED")
    );

    grpc.ready().await.expect("ready");
    let countdown = grpc
        .server_streaming(
            Request::new(Bytes::from_static(&[3])),
            PathAndQuery::from_static(COUNTDOWN),
            Raw,
        )
        .await
        .expect("server streaming");
    let mut replies = countdown.into_inner();
    let mut received = Vec::new();
    while let Some(message) = replies.message().await.expect("reply") {
        received.extend_from_slice(&message);
    }
    assert_eq!(received, [3, 2, 1]);

    grpc.ready().await.expect("ready");
    let sent = ["a", "bb", "ccc"].map(|text| Bytes::from_static(text.as_bytes()));
    let echoed = grpc
        .streaming(
            Request::new(stream::iter(sent.clone())),
            PathAndQuery::from_static(ECHO),
            Raw,
        )
        .await
        .expect("bidirectional streaming");
    let echoed: Vec<Bytes> = echoed
        .into_inner()
        .map(|message| message.expect("echo"))
        .collect()
        .await;
    assert_eq!(echoed, sent);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn streaming_mode_serves_every_call_type_and_bounds_each_message() {
    let running = app(true).start().await.expect("start");
    let plain = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client")
        .get(format!("http://{}/plain", running.http_addr()))
        .send()
        .await
        .expect("plain request");
    assert_eq!(plain.text().await.expect("plain body"), "plain");
    let mut grpc = client(&running).await;
    every_call_type_round_trips(&mut grpc).await;

    let oversized = Bytes::from(vec![b'x'; MESSAGE_LIMIT + 1]);
    let status = upper(&mut grpc, oversized)
        .await
        .expect_err("a unary message over max_message_bytes is refused");
    assert_eq!(status.code(), Code::ResourceExhausted, "{status:?}");
    drop(grpc);
    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn non_streaming_mode_bounds_the_whole_request_body() {
    let running = app(false).start().await.expect("start");
    let mut grpc = client(&running).await;
    every_call_type_round_trips(&mut grpc).await;

    // 5 字节帧头加载荷超过 `max_message_bytes` 时返回不带 `grpc-status` 的 413；tonic 解码为 `INTERNAL` 或 `UNKNOWN`（消息均含 413）。
    let oversized = Bytes::from(vec![b'x'; MESSAGE_LIMIT]);
    let status = upper(&mut grpc, oversized)
        .await
        .expect_err("a request body over max_message_bytes is refused");
    assert!(
        matches!(status.code(), Code::Internal | Code::Unknown),
        "{status:?}"
    );
    assert!(status.message().contains("413"), "{status:?}");
    drop(grpc);
    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tonic_routes_mount_through_the_http_router() {
    let routes = kxed::grpc::GrpcRoutes::new(Routed);
    let running = app_with(true, routes.into_parts().0)
        .start()
        .await
        .expect("start");
    let mut grpc = client(&running).await;

    grpc.ready().await.expect("ready");
    let reply = grpc
        .unary(
            Request::new(Bytes::from_static(b"routes")),
            PathAndQuery::from_static(ROUTED_UPPER),
            Raw,
        )
        .await
        .expect("unary through tonic Routes");
    assert_eq!(reply.into_inner(), Bytes::from_static(b"ROUTES"));

    // `Routes::new` 自带回 UNIMPLEMENTED 的 fallback，挂入后不能接管应用其余未匹配的 HTTP 路径。
    let http = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client");
    let missing = http
        .get(format!("http://{}/missing", running.http_addr()))
        .send()
        .await
        .expect("unmatched request");
    assert_eq!(missing.status(), reqwest::StatusCode::NOT_FOUND);
    assert!(
        missing.headers().get("grpc-status").is_none(),
        "{:?}",
        missing.headers()
    );
    let plain = http
        .get(format!("http://{}/plain", running.http_addr()))
        .send()
        .await
        .expect("plain request");
    assert_eq!(plain.text().await.expect("plain body"), "plain");
    drop(missing);
    drop(http);
    drop(grpc);
    running.shutdown().await.expect("shutdown");
}
