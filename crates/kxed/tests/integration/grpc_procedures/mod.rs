//! procedure 的 gRPC 适配器：method 名由 procedure 名生成，protobuf 按 descriptor 动态编解码。

mod consistency;
mod evolution;

use super::grpc_codec::Raw;
use bytes::Bytes;
use kxed::auth::{
    AccessResource, Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture, DenyReason,
    FilterPlan, FilterRequest,
};
use kxed::http::uri::PathAndQuery;
use kxed::identity::{GuardName, Identity};
use kxed::plugins::rpc::grpc::GrpcProceduresPlugin;
use kxed::prelude::*;
use kxed::procedure::{BearerResolution, IdentityResolution, ProcedureBind};
use std::sync::Arc;
use tonic::Request;
use tonic::client::Grpc;
use tonic::transport::{Channel, Endpoint};

#[derive(Debug, Clone, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
pub struct Echo {
    #[garde(skip)]
    pub text: String,
}

#[mutation(name = "grpc_it.echo", public)]
async fn echo(_ctx: &AppCtx, input: Echo) -> Result<String, AppErr> {
    Ok(input.text)
}

#[mutation(name = "grpc_it.secret", role = "admin")]
async fn secret(_ctx: &AppCtx, input: Echo) -> Result<String, AppErr> {
    Ok(input.text)
}

#[query(name = "grpc_it.ping", public)]
async fn ping(_ctx: &AppCtx) -> Result<String, AppErr> {
    Ok("pong".to_owned())
}

struct GrpcAuthorizer;

impl Authorizer for GrpcAuthorizer {
    fn inspect<'a>(
        &'a self,
        request: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        Box::pin(async move {
            let allowed = match request.action.as_str() {
                "role:admin" => request.principal.id() == "admin",
                "update" => true,
                _ => false,
            };
            if allowed {
                Ok(AuthzDecision::allow(vec!["grpc-it".to_owned()], 0))
            } else {
                Ok(AuthzDecision::deny(
                    Vec::new(),
                    DenyReason::NoMatchingPermit,
                    0,
                ))
            }
        })
    }

    fn plan_filter<'a>(
        &'a self,
        _request: &'a FilterRequest,
    ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
        Box::pin(async move { Ok(FilterPlan::AllowAll) })
    }
}

struct Record(i64);

impl AccessResource for Record {
    const ENTITY_TYPE: &'static str = "Record";

    fn resource_id(&self) -> String {
        self.0.to_string()
    }
}

struct Found<T>(Record, std::marker::PhantomData<T>);
struct RecordTable;

impl ProcedureBind for Found<RecordTable> {
    type Key = i64;
    type Resource = Record;
    async fn bind(_ctx: &AppCtx, key: i64) -> Result<Self, AppErr> {
        (key == 0 || key == 7)
            .then_some(Self(Record(key), std::marker::PhantomData))
            .ok_or_else(AppErr::not_found)
    }
    fn resource(&self) -> &Record {
        &self.0
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
pub struct RenameRecord {
    #[garde(length(min = 1))]
    pub title: String,
}

#[mutation(name = "grpc_it.rename_record", can = "update")]
async fn rename_record(
    _ctx: &AppCtx,
    rec: Found<RecordTable>,
    input: RenameRecord,
) -> Result<String, AppErr> {
    Ok(format!("{}:{}", rec.0.0, input.title))
}

fn default_limit() -> i64 {
    42
}

#[derive(Debug, Clone, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
pub struct ZeroInput {
    #[garde(skip)]
    pub active: bool,
    #[garde(skip)]
    pub big: i64,
    #[garde(skip)]
    pub count: i64,
    #[garde(skip)]
    #[serde(default = "default_limit")]
    pub limit: i64,
    #[garde(skip)]
    pub note: Option<String>,
    #[garde(skip)]
    pub opt_num: Option<i64>,
    #[garde(skip)]
    pub opt_tags: Option<Vec<String>>,
    #[garde(skip)]
    pub tags: Vec<String>,
    #[garde(skip)]
    pub text: String,
}

#[mutation(name = "grpc_it.zero", public)]
async fn zero_check(_ctx: &AppCtx, input: ZeroInput) -> Result<String, AppErr> {
    Ok(serde_json::to_string(&input).expect("json"))
}

pub(super) async fn start() -> kxed::app::Running {
    let mut loader = ConfigLoader::testing();
    for (k, v) in [
        ("fabric.cluster.bind", "127.0.0.1:0"),
        ("fabric.gossip.bind", "127.0.0.1:0"),
        ("server.http.bind", "127.0.0.1:0"),
        ("tasks.storage.url", "sqlite::memory:"),
        ("server.http.h2.enabled", "true"),
        ("server.http.h2.h2c", "true"),
        ("rpc.min_api_version", "2"),
    ] {
        loader = loader.with_override(k, v).expect("override");
    }
    let bearer = BearerResolution::new(|tok| async move {
        match tok.as_ref() {
            "ok" | "admin" => {
                let g = GuardName::new("user").unwrap();
                let subject = if tok.as_ref() == "admin" {
                    "admin"
                } else {
                    "alice"
                };
                Ok(Arc::new(Identity::new(g, subject, "bearer").unwrap()))
            }
            _ => Err(AppErr::unauthorized()),
        }
    });
    let id_res = IdentityResolution::new(|c, _| async move {
        Identity::new(c.guard, c.subject.as_ref(), "bearer").map_err(AppErr::internal)
    });
    let authorizer: Arc<dyn Authorizer> = Arc::new(GrpcAuthorizer);
    App::new()
        .config(loader)
        .provide(bearer)
        .provide(id_res)
        .provide(authorizer)
        .plugin(GrpcProceduresPlugin::new().with_ephemeral_field_numbers())
        .start()
        .await
        .expect("start")
}

pub(super) async fn client(running: &kxed::app::Running) -> Grpc<Channel> {
    let url = format!("http://{}", running.http_addr());
    Grpc::new(Endpoint::from_shared(url).unwrap().connect().await.unwrap())
}

pub(super) fn echo_payload(text: &str) -> Bytes {
    let mut bytes = vec![0x0a, u8::try_from(text.len()).expect("short text")];
    bytes.extend_from_slice(text.as_bytes());
    Bytes::from(bytes)
}

pub(super) fn value_str(payload: &Bytes) -> String {
    assert_eq!(payload[0], 0x0a);
    let (mut len, mut shift, mut pos) = (0usize, 0u32, 1usize);
    loop {
        let byte = payload[pos];
        pos += 1;
        len |= usize::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            break;
        }
        shift += 7;
    }
    String::from_utf8(payload[pos..pos + len].to_vec()).expect("utf8")
}

pub(super) fn push_varint(buf: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        buf.push((v as u8 & 0x7f) | 0x80);
        v >>= 7;
    }
    buf.push(v as u8);
}

pub(super) async fn call(
    grpc: &mut Grpc<Channel>,
    path: &'static str,
    body: Bytes,
    hdrs: &[(&'static str, &str)],
) -> Result<Bytes, tonic::Status> {
    let mut req = Request::new(body);
    for (k, v) in hdrs {
        req.metadata_mut().insert(*k, v.parse().unwrap());
    }
    grpc.ready().await.expect("ready");
    grpc.unary(req, PathAndQuery::from_static(path), Raw)
        .await
        .map(tonic::Response::into_inner)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_generated_method_runs_the_procedure() {
    let running = start().await;
    let mut g = client(&running).await;
    let ok = call(
        &mut g,
        "/kxed.rpc.Kxed/GrpcItEcho",
        echo_payload("hello"),
        &[],
    )
    .await;
    assert_eq!(value_str(&ok.expect("unary")), "hello");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_explicit_old_api_version_returns_failed_precondition() {
    let running = start().await;
    let mut g = client(&running).await;
    let p = "/kxed.rpc.Kxed/GrpcItEcho";
    for (v, msg) in [("1", "API version 1"), ("invalid", "API version 0")] {
        let e = call(&mut g, p, echo_payload("old"), &[("x-kxed-api", v)])
            .await
            .expect_err("old");
        assert_eq!(e.code(), tonic::Code::FailedPrecondition);
        assert_eq!(
            e.metadata().get("kxed-error").unwrap(),
            "rpc_upgrade_required"
        );
        assert!(e.message().contains(msg), "{e}");
    }
    let ok = call(&mut g, p, echo_payload("cur"), &[("x-kxed-api", "2")]).await;
    assert_eq!(value_str(&ok.expect("cur")), "cur");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unknown_method_still_checks_the_api_version() {
    let running = start().await;
    let mut g = client(&running).await;
    let p = "/kxed.rpc.Kxed/Missing";
    for (hdrs, expected) in [
        (&[("x-kxed-api", "1")][..], tonic::Code::FailedPrecondition),
        (&[("x-kxed-api", "2")][..], tonic::Code::NotFound),
        (&[][..], tonic::Code::NotFound),
    ] {
        let e = call(&mut g, p, Bytes::new(), hdrs)
            .await
            .expect_err("missing");
        assert_eq!(e.code(), expected, "{e}");
    }
}
