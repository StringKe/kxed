//! 独立顶层测试二进制：验证带 `recent_auth` 的 gRPC procedure 在 protobuf 解码失败时走完整准入（不污染 `integration` 全局注册表）。
#![cfg(all(feature = "http2", feature = "rpc-grpc"))]

use bytes::{Buf, BufMut, Bytes};
use kxed::http::uri::PathAndQuery;
use kxed::identity::{GuardName, Identity};
use kxed::plugins::rpc::grpc::GrpcProceduresPlugin;
use kxed::prelude::*;
use kxed::procedure::{
    AUTH_PASSWORD_CONFIRMATION_REQUIRED, BearerResolution, IdentityResolution, RecentAuthVerifier,
};
use std::sync::Arc;
use std::time::Duration;
use tonic::client::Grpc;
use tonic::codec::{Codec, DecodeBuf, Decoder, EncodeBuf, Encoder};
use tonic::transport::{Channel, Endpoint};
use tonic::{Request, Status};

#[derive(Clone, Copy, Default)]
struct Raw;
struct RawEncoder;
struct RawDecoder;

impl Encoder for RawEncoder {
    type Item = Bytes;
    type Error = Status;
    fn encode(&mut self, item: Bytes, dst: &mut EncodeBuf<'_>) -> Result<(), Status> {
        dst.put_slice(&item);
        Ok(())
    }
}

impl Decoder for RawDecoder {
    type Item = Bytes;
    type Error = Status;
    fn decode(&mut self, src: &mut DecodeBuf<'_>) -> Result<Option<Bytes>, Status> {
        Ok(Some(src.copy_to_bytes(src.remaining())))
    }
}

impl Codec for Raw {
    type Encode = Bytes;
    type Decode = Bytes;
    type Encoder = RawEncoder;
    type Decoder = RawDecoder;
    fn encoder(&mut self) -> RawEncoder {
        RawEncoder
    }
    fn decoder(&mut self) -> RawDecoder {
        RawDecoder
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
pub struct Echo {
    #[garde(skip)]
    pub text: String,
}

#[mutation(name = "grpc_ra.confirm", recent_auth = "15m")]
async fn confirm(_ctx: &AppCtx, input: Echo) -> Result<String, AppErr> {
    Ok(input.text)
}

struct OnlyFresh;
impl RecentAuthVerifier for OnlyFresh {
    fn verify(
        &self,
        _: &AppCtx,
        _: &Identity,
        conf: Option<&str>,
        _: Duration,
    ) -> Result<(), AppErr> {
        match conf {
            Some("fresh") => Ok(()),
            _ => Err(AUTH_PASSWORD_CONFIRMATION_REQUIRED.err("confirmation required")),
        }
    }
}

async fn call(
    grpc: &mut Grpc<Channel>,
    body: Bytes,
    hdrs: &[(&'static str, &str)],
) -> Result<Bytes, Status> {
    let mut req = Request::new(body);
    for (k, v) in hdrs {
        req.metadata_mut().insert(*k, v.parse().unwrap());
    }
    grpc.ready().await.expect("ready");
    let pq = PathAndQuery::from_static("/kxed.rpc.Kxed/GrpcRaConfirm");
    grpc.unary(req, pq, Raw)
        .await
        .map(tonic::Response::into_inner)
}

#[tokio::test(flavor = "multi_thread")]
async fn recent_auth_matches_between_valid_and_corrupt_protobuf_payloads() {
    let mut loader = ConfigLoader::testing();
    for (k, v) in [
        ("fabric.cluster.bind", "127.0.0.1:0"),
        ("fabric.gossip.bind", "127.0.0.1:0"),
        ("server.http.bind", "127.0.0.1:0"),
        ("tasks.storage.url", "sqlite::memory:"),
        ("server.http.h2.enabled", "true"),
        ("server.http.h2.h2c", "true"),
    ] {
        loader = loader.with_override(k, v).expect("override");
    }
    let bearer = BearerResolution::new(|tok| async move {
        if tok.as_ref() == "ok" {
            let g = GuardName::new("user").unwrap();
            Ok(Arc::new(Identity::new(g, "alice", "bearer").unwrap()))
        } else {
            Err(AppErr::unauthorized())
        }
    });
    let id_res = IdentityResolution::new(|c, _| async move {
        Identity::new(c.guard, c.subject.as_ref(), "bearer").map_err(AppErr::internal)
    });
    let running = App::new()
        .config(loader)
        .provide(bearer)
        .provide(id_res)
        .provide(Arc::new(OnlyFresh) as Arc<dyn RecentAuthVerifier>)
        .plugin(GrpcProceduresPlugin::new().with_ephemeral_field_numbers())
        .start()
        .await
        .expect("start");
    let url = format!("http://{}", running.http_addr());
    let mut g = Grpc::new(Endpoint::from_shared(url).unwrap().connect().await.unwrap());

    let valid = Bytes::from_static(b"\x0a\x02hi");
    let corrupt = Bytes::from_static(&[0x0a, 0x05, b'a']);
    let auth = [("authorization", "Bearer ok")];
    let fresh = [
        ("authorization", "Bearer ok"),
        ("x-password-confirmation", "fresh"),
    ];

    let anon = call(&mut g, corrupt.clone(), &[]).await.expect_err("anon");
    assert_eq!(anon.code(), tonic::Code::Unauthenticated, "{anon}");

    let stale_valid = call(&mut g, valid.clone(), &auth)
        .await
        .expect_err("stale valid");
    assert_eq!(stale_valid.code(), tonic::Code::PermissionDenied);
    assert_eq!(
        stale_valid.metadata().get("kxed-error").unwrap(),
        "auth_password_confirmation_required"
    );

    let stale_corrupt = call(&mut g, corrupt.clone(), &auth)
        .await
        .expect_err("stale corrupt");
    assert_eq!(stale_corrupt.code(), tonic::Code::PermissionDenied);
    assert_eq!(
        stale_corrupt.metadata().get("kxed-error").unwrap(),
        "auth_password_confirmation_required"
    );

    let fresh_corrupt = call(&mut g, corrupt, &fresh)
        .await
        .expect_err("fresh corrupt");
    assert_eq!(fresh_corrupt.code(), tonic::Code::InvalidArgument);

    let ok = call(&mut g, valid, &fresh).await.expect("fresh valid");
    assert_eq!(&ok[..], b"\x0a\x02hi");
}
