//! `server.http.grpc.streaming`：客户端流式 RPC 的累计字节可以超过 `max_body_bytes`、时长可以超过
//! `handler_timeout`，单条消息超过 `max_message_bytes` 得到 RESOURCE_EXHAUSTED；停机时未结束的流以
//! CANCELLED 结束，停机不记退出错误。服务端与客户端都用 tonic，消息是不经 protobuf 的原始字节。

use super::grpc_codec::Raw;
use axum::http::uri::PathAndQuery;
use bytes::Bytes;
use futures_util::{stream, Stream, StreamExt};
use kxed::prelude::*;
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;
use tonic::server::{ClientStreamingService, StreamingService};
use tonic::{Code, Request, Response, Status, Streaming};

const SUM: &str = "/kxed.test.Bytes/Sum";
const ECHO: &str = "/kxed.test.Bytes/Echo";
const MESSAGE_LIMIT: usize = 16 * 1024;

type Reply<T> = Pin<Box<dyn Future<Output = Result<Response<T>, Status>> + Send>>;
type Echoed = Pin<Box<dyn Stream<Item = Result<Bytes, Status>> + Send>>;

/// 累加全部请求消息的字节数，以 8 字节大端整数回复。
struct Sum;

impl ClientStreamingService<Bytes> for Sum {
    type Response = Bytes;
    type Future = Reply<Bytes>;

    fn call(&mut self, request: Request<Streaming<Bytes>>) -> Self::Future {
        Box::pin(async move {
            let mut messages = request.into_inner();
            let mut total = 0_u64;
            while let Some(message) = messages.message().await? {
                total += message.len() as u64;
            }
            Ok(Response::new(Bytes::copy_from_slice(&total.to_be_bytes())))
        })
    }
}

struct Echo;

impl StreamingService<Bytes> for Echo {
    type Response = Bytes;
    type ResponseStream = Echoed;
    type Future = Reply<Echoed>;

    fn call(&mut self, request: Request<Streaming<Bytes>>) -> Self::Future {
        Box::pin(async move { Ok(Response::new(Box::pin(request.into_inner()) as Echoed)) })
    }
}

fn app() -> App {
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
        ("server.http.grpc.streaming", "true"),
        ("server.http.max_body_bytes", "65536"),
        ("server.http.handler_timeout", "300ms"),
    ] {
        loader = loader.with_override(path, value).expect("override");
    }
    let loader = loader
        .with_override("server.http.grpc.max_message_bytes", MESSAGE_LIMIT)
        .expect("override");
    let config = RuntimeConfig::from_repository(loader.load().expect("load")).expect("config");
    App::new().runtime_config(config).routes(|router| {
        router.post(SUM, |request: axum::extract::Request| async move {
            let response = tonic::server::Grpc::new(Raw)
                .client_streaming(Sum, request)
                .await;
            response.map(axum::body::Body::new)
        });
        router.post(ECHO, |request: axum::extract::Request| async move {
            let response = tonic::server::Grpc::new(Raw).streaming(Echo, request).await;
            response.map(axum::body::Body::new)
        });
    })
}

async fn client(running: &Running) -> tonic::client::Grpc<tonic::transport::Channel> {
    let channel =
        tonic::transport::Endpoint::from_shared(format!("http://{}", running.http_addr()))
            .expect("endpoint")
            .connect()
            .await
            .expect("connect");
    let mut client = tonic::client::Grpc::new(channel);
    client.ready().await.expect("ready");
    client
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_long_client_stream_is_bounded_per_message_not_in_total() {
    let running = app().start().await.expect("start");
    let mut grpc = client(&running).await;
    // 40 × 8KiB 共 320KiB，超过 max_body_bytes 的 64KiB；逐条间隔让总时长超过 300ms 的 handler_timeout。
    let messages = stream::iter(0..40).then(|_| async {
        tokio::time::sleep(Duration::from_millis(15)).await;
        Bytes::from(vec![7_u8; 8 * 1024])
    });
    let reply = grpc
        .client_streaming(Request::new(messages), PathAndQuery::from_static(SUM), Raw)
        .await
        .expect("a long stream within the message limit succeeds");
    assert_eq!(
        reply.into_inner().as_ref(),
        &(40_u64 * 8 * 1024).to_be_bytes()
    );

    let oversized = stream::iter([Bytes::from(vec![1_u8; MESSAGE_LIMIT + 1])]);
    grpc.ready().await.expect("ready");
    let status = grpc
        .client_streaming(Request::new(oversized), PathAndQuery::from_static(SUM), Raw)
        .await
        .expect_err("a message over max_message_bytes is refused");
    assert_eq!(status.code(), Code::ResourceExhausted, "{status:?}");
    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_open_stream_is_cancelled_on_shutdown_without_an_exit_error() {
    let running = app().start().await.expect("start");
    let mut grpc = client(&running).await;
    let open = stream::once(async { Bytes::from_static(b"ping") }).chain(stream::pending());
    let response = grpc
        .streaming(Request::new(open), PathAndQuery::from_static(ECHO), Raw)
        .await
        .expect("open the stream");
    let mut echoed = response.into_inner();
    let first = echoed.message().await.expect("first echo");
    assert_eq!(first.as_deref(), Some(&b"ping"[..]));

    let shutdown = tokio::spawn(running.shutdown());
    let ended = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, echoed.message())
        .await
        .expect("the stream ends during shutdown")
        .expect_err("the stream ends with a status");
    assert_eq!(ended.code(), Code::Cancelled, "{ended:?}");
    shutdown
        .await
        .expect("shutdown task")
        .expect("a stream cancelled at the drain cutoff is not an exit error");
}
