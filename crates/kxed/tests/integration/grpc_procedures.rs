//! procedure 的 gRPC 适配器：method 名由 procedure 名生成，protobuf 按 descriptor 动态编解码。

use super::grpc_codec::Raw;
use axum::http::uri::PathAndQuery;
use bytes::Bytes;
use kxed::plugins::rpc_grpc::GrpcProceduresPlugin;
use kxed::prelude::*;
use tonic::client::Grpc;
use tonic::transport::{Channel, Endpoint};
use tonic::Request;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, garde::Validate, utoipa::ToSchema)]
pub struct Echo {
    #[garde(skip)]
    pub text: String,
}

#[mutation(name = "grpc_it.echo", public)]
async fn echo(_ctx: &AppCtx, input: Echo) -> Result<String, AppErr> {
    Ok(input.text)
}

#[query(name = "grpc_it.ping", public)]
async fn ping(_ctx: &AppCtx) -> Result<String, AppErr> {
    Ok("pong".to_owned())
}

async fn start() -> kxed::app::Running {
    let mut loader = ConfigLoader::testing();
    for (path, value) in [
        ("fabric.cluster.bind", "127.0.0.1:0"),
        ("fabric.gossip.bind", "127.0.0.1:0"),
        ("server.http.bind", "127.0.0.1:0"),
        ("tasks.storage.url", "sqlite::memory:"),
        ("server.http.h2.enabled", "true"),
        ("server.http.h2.h2c", "true"),
        ("rpc.min_api_version", "2"),
    ] {
        loader = loader.with_override(path, value).expect("override");
    }
    App::new()
        .config(loader)
        .plugin(GrpcProceduresPlugin::new())
        .start()
        .await
        .expect("start")
}

async fn client(running: &kxed::app::Running) -> Grpc<Channel> {
    let channel = Endpoint::from_shared(format!("http://{}", running.http_addr()))
        .expect("endpoint")
        .connect()
        .await
        .expect("connect");
    Grpc::new(channel)
}

/// `Echo { text }` 的 protobuf 编码：字段 1，string。
fn echo_payload(text: &str) -> Bytes {
    let mut bytes = vec![0x0a, u8::try_from(text.len()).expect("short text")];
    bytes.extend_from_slice(text.as_bytes());
    Bytes::from(bytes)
}

/// `<Method>Output` 只有一个 `value` 字段。
fn value_of(payload: &Bytes) -> &[u8] {
    assert_eq!(payload[0], 0x0a, "the output starts with field 1");
    let length = payload[1] as usize;
    &payload[2..2 + length]
}

#[tokio::test(flavor = "multi_thread")]
async fn a_generated_method_runs_the_procedure() {
    let running = start().await;
    let mut grpc = client(&running).await;

    grpc.ready().await.expect("ready");
    let reply = grpc
        .unary(
            Request::new(echo_payload("hello")),
            PathAndQuery::from_static("/kxed.rpc.Kxed/GrpcItEcho"),
            Raw,
        )
        .await
        .expect("unary");
    assert_eq!(value_of(&reply.into_inner()), b"hello");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_explicit_old_api_version_returns_failed_precondition() {
    let running = start().await;
    let mut grpc = client(&running).await;

    for (version, expected_message) in [("1", "API version 1"), ("invalid", "API version 0")] {
        let mut request = Request::new(echo_payload("old client"));
        request
            .metadata_mut()
            .insert("x-kxed-api", version.parse().unwrap());
        grpc.ready().await.expect("ready");
        let error = grpc
            .unary(
                request,
                PathAndQuery::from_static("/kxed.rpc.Kxed/GrpcItEcho"),
                Raw,
            )
            .await
            .expect_err("old client");
        assert_eq!(error.code(), tonic::Code::FailedPrecondition);
        assert_eq!(
            error.metadata().get("kxed-error").unwrap(),
            "rpc_upgrade_required"
        );
        assert!(error.message().contains(expected_message), "{error}");
    }

    let mut current = Request::new(echo_payload("current client"));
    current
        .metadata_mut()
        .insert("x-kxed-api", "2".parse().unwrap());
    grpc.ready().await.expect("ready");
    let reply = grpc
        .unary(
            current,
            PathAndQuery::from_static("/kxed.rpc.Kxed/GrpcItEcho"),
            Raw,
        )
        .await
        .expect("current client");
    assert_eq!(value_of(&reply.into_inner()), b"current client");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unknown_method_still_checks_the_api_version() {
    let running = start().await;
    let mut grpc = client(&running).await;

    for (version, expected) in [
        (Some("1"), tonic::Code::FailedPrecondition),
        (Some("2"), tonic::Code::NotFound),
        (None, tonic::Code::NotFound),
    ] {
        let mut request = Request::new(Bytes::new());
        if let Some(version) = version {
            request
                .metadata_mut()
                .insert("x-kxed-api", version.parse().unwrap());
        }
        grpc.ready().await.expect("ready");
        let error = grpc
            .unary(
                request,
                PathAndQuery::from_static("/kxed.rpc.Kxed/Missing"),
                Raw,
            )
            .await
            .expect_err("unknown method");
        assert_eq!(error.code(), expected, "{error}");
    }
}
