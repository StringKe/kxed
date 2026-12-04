use super::layers::Quota;
use super::{anonymous, as_user, state};
use crate::procedure::{
    mutation, query, subscription, CallRequest, Capabilities, EventStream, LayerKey, Origin,
    ProcedureDescriptor, ProcedureLayer, ProcedureLayers, ReliablePush, Replay, Session,
    SharedReliablePush, SharedTopicBus, Streamed, TopicBus, TopicEvent, WireOutput,
};
use futures_util::future::BoxFuture;
use futures_util::StreamExt;
use kxed_core::{AppCtx, AppErr, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::any::Any;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use utoipa::ToSchema;

const GUARD_LIMIT: Quota = Quota(10);

#[derive(Debug, Serialize, Deserialize, garde::Validate, ToSchema)]
struct RequiredTitle {
    #[garde(length(chars, min = 1, max = 16))]
    title: String,
}

fn default_page() -> u32 {
    7
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, garde::Validate, ToSchema)]
struct CustomDefaults {
    #[serde(default = "default_page")]
    #[garde(range(min = 1))]
    page: u32,
    #[serde(default)]
    #[garde(skip)]
    tag: Option<String>,
}

#[mutation(
    name = "test.admit_guarded",
    permission = "note.write",
    rate_limit = GUARD_LIMIT
)]
async fn admit_guarded(_ctx: &AppCtx, input: RequiredTitle) -> Result<String, AppErr> {
    Ok(input.title)
}

#[query(name = "test.opt_defaults", public)]
async fn opt_defaults(_ctx: &AppCtx, input: CustomDefaults) -> Result<CustomDefaults, AppErr> {
    Ok(input)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, garde::Validate, ToSchema)]
#[serde(transparent)]
struct DynamicJson(#[garde(skip)] Value);

#[query(name = "test.opt_dynamic", public)]
async fn opt_dynamic(_ctx: &AppCtx, input: DynamicJson) -> Result<Value, AppErr> {
    Ok(input.0)
}

#[query(name = "test.opt_option", public)]
async fn opt_option(
    _ctx: &AppCtx,
    input: Option<CustomDefaults>,
) -> Result<Option<CustomDefaults>, AppErr> {
    Ok(input)
}

#[query(name = "test.opt_required", public)]
async fn opt_required(_ctx: &AppCtx, input: RequiredTitle) -> Result<String, AppErr> {
    Ok(input.title)
}

#[query(name = "test.opt_unit", public)]
async fn opt_unit(_ctx: &AppCtx) -> Result<String, AppErr> {
    Ok("ok".to_owned())
}

#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
struct CursorEvent {
    n: u64,
}

#[derive(Debug, Serialize, Deserialize, garde::Validate, ToSchema)]
struct CursorInput {
    #[garde(length(chars, min = 1))]
    id: String,
}

#[subscription(
    name = "test.cursor_dedup",
    topic = "cursor.{id}",
    emits = CursorEvent,
    delivery = "reliable",
    public
)]
async fn cursor_dedup(_ctx: &AppCtx, _input: CursorInput) -> Result<Streamed<CursorEvent>, AppErr> {
    Ok(Streamed::new(futures_util::stream::pending()))
}

struct CountingLayer(Arc<AtomicUsize>);

impl ProcedureLayer for CountingLayer {
    fn accepts(&self, argument: &(dyn Any + Send + Sync)) -> Result<(), String> {
        argument
            .downcast_ref::<Quota>()
            .map(drop)
            .ok_or_else(|| "expects Quota".to_owned())
    }

    fn before<'a>(
        &'a self,
        _ctx: &'a AppCtx,
        _descriptor: &'static ProcedureDescriptor,
        _key: &'a LayerKey,
        _argument: &'static (dyn Any + Send + Sync),
    ) -> BoxFuture<'a, Result<(), AppErr>> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Box::pin(std::future::ready(Ok(())))
    }
}

fn open(ctx: AppCtx) -> Session {
    Session::open(
        ctx,
        Origin::Remote {
            client_ip: Some(std::net::IpAddr::from([127, 0, 0, 1])),
        },
        None,
        Capabilities::HTTP,
    )
    .unwrap()
}

#[tokio::test]
async fn admit_runs_once_before_decode_on_wire_calls() {
    let state = state();
    let hits = Arc::new(AtomicUsize::new(0));
    state
        .insert(
            "test",
            ProcedureLayers::new().with("rate_limit", CountingLayer(Arc::clone(&hits))),
        )
        .unwrap();

    for bad_input in [json!({}), Value::Null, json!({ "title": 123 })] {
        let err = open(anonymous(&state))
            .call(CallRequest::new("test.admit_guarded", bad_input))
            .await
            .unwrap_err();
        assert_eq!(err.status(), StatusCode::UNAUTHORIZED);
        assert!(!err.to_string().contains("title"));
    }
    assert_eq!(hits.load(Ordering::SeqCst), 0);

    let forbidden = open(as_user(&state, "sam"))
        .call(CallRequest::new("test.admit_guarded", json!({})))
        .await
        .unwrap_err();
    assert_eq!(forbidden.status(), StatusCode::FORBIDDEN);
    assert!(!forbidden.to_string().contains("title"));
    assert_eq!(hits.load(Ordering::SeqCst), 0);

    let missing = open(as_user(&state, "ann"))
        .call(CallRequest::new("test.admit_guarded", json!({})))
        .await
        .unwrap_err();
    assert_eq!(missing.status(), StatusCode::BAD_REQUEST);
    assert_eq!(missing.code(), Some("invalid_json"));
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    let invalid = open(as_user(&state, "ann"))
        .call(CallRequest::new(
            "test.admit_guarded",
            json!({ "title": "" }),
        ))
        .await
        .unwrap_err();
    assert_eq!(invalid.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(hits.load(Ordering::SeqCst), 2);

    let ok = open(as_user(&state, "ann"))
        .call(CallRequest::new(
            "test.admit_guarded",
            json!({ "title": "hi" }),
        ))
        .await
        .unwrap();
    assert!(matches!(ok, WireOutput::Value(v) if v == json!("hi")));
    assert_eq!(hits.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn omitted_input_fills_optional_struct_defaults_without_coercing_explicit_null_or_arrays() {
    let state = state();
    let session = open(anonymous(&state));

    for request in [
        CallRequest::new("test.opt_defaults", Value::Null).with_omitted_input(true),
        CallRequest::new("test.opt_defaults", json!({})),
    ] {
        let out = session.call(request).await.unwrap();
        assert!(matches!(
            out,
            WireOutput::Value(v) if v == json!({ "page": 7, "tag": null })
        ));
    }

    for rejected in [Value::Null, json!(["not-a-number"])] {
        let err = session
            .call(CallRequest::new("test.opt_defaults", rejected))
            .await
            .unwrap_err();
        assert_eq!(err.status(), StatusCode::BAD_REQUEST);
        assert_eq!(err.code(), Some("invalid_json"));
    }

    for request in [
        CallRequest::new("test.opt_dynamic", Value::Null).with_omitted_input(true),
        CallRequest::new("test.opt_dynamic", Value::Null),
    ] {
        let dyn_null = session.call(request).await.unwrap();
        assert!(matches!(dyn_null, WireOutput::Value(Value::Null)));
    }

    let dyn_arr = session
        .call(CallRequest::new("test.opt_dynamic", json!([1, 2])))
        .await
        .unwrap();
    assert!(matches!(dyn_arr, WireOutput::Value(v) if v == json!([1, 2])));

    for request in [
        CallRequest::new("test.opt_option", Value::Null).with_omitted_input(true),
        CallRequest::new("test.opt_option", Value::Null),
    ] {
        let opt_null = session.call(request).await.unwrap();
        assert!(matches!(opt_null, WireOutput::Value(Value::Null)));
    }

    for request in [
        CallRequest::new("test.opt_required", Value::Null).with_omitted_input(true),
        CallRequest::new("test.opt_required", Value::Null),
        CallRequest::new("test.opt_required", json!({})),
    ] {
        let req_err = session.call(request).await.unwrap_err();
        assert_eq!(req_err.status(), StatusCode::BAD_REQUEST);
        assert_eq!(req_err.code(), Some("invalid_json"));
    }

    for request in [
        CallRequest::new("test.opt_unit", Value::Null).with_omitted_input(true),
        CallRequest::new("test.opt_unit", Value::Null),
        CallRequest::new("test.opt_unit", json!({})),
    ] {
        let unit_ok = session.call(request).await.unwrap();
        assert!(matches!(unit_ok, WireOutput::Value(v) if v == json!("ok")));
    }
    let unit_extra = session
        .call(CallRequest::new("test.opt_unit", json!({ "extra": 1 })))
        .await
        .unwrap_err();
    assert_eq!(unit_extra.status(), StatusCode::BAD_REQUEST);
}

struct RacyTopicBus;

impl TopicBus for RacyTopicBus {
    fn publish(
        &self,
        _ctx: AppCtx,
        _topic: String,
        _event: TopicEvent,
    ) -> BoxFuture<'static, Result<usize, AppErr>> {
        Box::pin(std::future::ready(Ok(0)))
    }

    fn subscribe(
        &self,
        _ctx: AppCtx,
        _topic: String,
    ) -> BoxFuture<'static, Result<EventStream, AppErr>> {
        Box::pin(std::future::ready(Ok(futures_util::stream::iter([
            Ok(TopicEvent {
                seq: 1,
                epoch: None,
                name: "CursorEvent".to_owned(),
                payload: json!({ "n": 1 }),
            }),
            Ok(TopicEvent {
                seq: 2,
                epoch: None,
                name: "CursorEvent".to_owned(),
                payload: json!({ "n": 2 }),
            }),
        ])
        .boxed())))
    }
}

struct EmptyReplayPush;

impl ReliablePush for EmptyReplayPush {
    fn append(
        &self,
        _ctx: AppCtx,
        _topic: String,
        _name: String,
        _payload: Value,
    ) -> BoxFuture<'static, Result<u64, AppErr>> {
        Box::pin(std::future::ready(Ok(1)))
    }

    fn replay(
        &self,
        _ctx: AppCtx,
        _topic: String,
        _after: u64,
        _limit: usize,
    ) -> BoxFuture<'static, Result<Replay, AppErr>> {
        Box::pin(std::future::ready(Ok(Replay::default())))
    }
}

#[tokio::test]
async fn empty_replay_keeps_client_cursor_for_live_dedup() {
    let state = state();
    state
        .insert("test", SharedTopicBus::new(Arc::new(RacyTopicBus)))
        .unwrap();
    state
        .insert("test", SharedReliablePush::new(Arc::new(EmptyReplayPush)))
        .unwrap();
    let session = open(anonymous(&state));
    let output = session
        .call(CallRequest::new("test.cursor_dedup", json!({ "id": "r1" })).resume_from(Some(1)))
        .await
        .unwrap();
    let WireOutput::Stream(mut stream) = output else {
        panic!("expected stream");
    };
    let first = stream.next().await.unwrap().unwrap();
    assert_eq!(first.seq, 2, "seq 1 from live race must be deduplicated");
    assert_eq!(first.value, json!({ "n": 2 }));
}
