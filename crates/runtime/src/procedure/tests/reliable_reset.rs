use super::{as_user, state};
use crate::procedure::{
    CallRequest, Capabilities, EventStream, Origin, ReliablePush, Replay, Session,
    SharedReliablePush, SharedTopicBus, Streamed, TOPIC_LAGGED, TopicBus, TopicEvent, WireOutput,
    subscription,
};
use futures_util::StreamExt;
use futures_util::future::BoxFuture;
use kxed_core::{AppCtx, AppErr, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;
use utoipa::ToSchema;

#[derive(Clone, Debug, Deserialize, Serialize, ToSchema, garde::Validate)]
struct ResetInput {
    #[garde(range(min = 1))]
    id: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize, ToSchema)]
struct ResettableEvent {
    id: u64,
}

async fn resettable_snapshot(_ctx: &AppCtx) -> Result<ResettableEvent, AppErr> {
    Ok(ResettableEvent { id: 0 })
}

#[subscription(
    name = "test.resettable_snapshot",
    topic = "reset.{id}",
    emits = ResettableEvent,
    delivery = "reliable",
    snapshot = resettable_snapshot
)]
async fn resettable_snapshot_sub(
    _ctx: &AppCtx,
    _input: ResetInput,
) -> Result<Streamed<ResettableEvent>, AppErr> {
    Ok(Streamed::new(futures_util::stream::pending()))
}

struct ResetTopicBus;

impl TopicBus for ResetTopicBus {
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
        let ev = TopicEvent {
            seq: 1,
            epoch: None,
            name: "ResettableEvent".to_owned(),
            payload: json!({ "id": 7 }),
        };
        Box::pin(std::future::ready(Ok(
            futures_util::stream::iter([Ok(ev)]).boxed()
        )))
    }
}

struct ResetPush(u64);

impl ReliablePush for ResetPush {
    fn append(
        &self,
        _ctx: AppCtx,
        _topic: String,
        _name: String,
        _payload: Value,
    ) -> BoxFuture<'static, Result<u64, AppErr>> {
        Box::pin(std::future::ready(Ok(self.0)))
    }

    fn replay(
        &self,
        _ctx: AppCtx,
        _topic: String,
        after: u64,
        _limit: usize,
    ) -> BoxFuture<'static, Result<Replay, AppErr>> {
        let lagged = after > self.0;
        Box::pin(std::future::ready(Ok(Replay {
            events: Vec::new(),
            lagged,
            epoch: None,
        })))
    }
}

#[tokio::test]
async fn snapshot_subscription_rejects_stale_cursor_with_topic_lagged_and_resumes_fresh() {
    let state = state();
    state
        .insert("test", SharedTopicBus::new(Arc::new(ResetTopicBus)))
        .unwrap();
    state
        .insert("test", SharedReliablePush::new(Arc::new(ResetPush(1))))
        .unwrap();
    let session = Session::open(
        as_user(&state, "ann"),
        Origin::Remote { client_ip: None },
        None,
        Capabilities::HTTP,
    )
    .unwrap();
    let req = || CallRequest::new("test.resettable_snapshot", json!({ "id": 1 }));

    let err = session.call(req().resume_from(Some(10))).await.unwrap_err();
    assert_eq!(err.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(err.code(), Some(TOPIC_LAGGED));

    let WireOutput::Stream(mut stream) = session.call(req()).await.unwrap() else {
        panic!("expected stream");
    };
    let snap = stream.next().await.unwrap().unwrap();
    assert_eq!((snap.seq, snap.value), (0, json!({ "id": 0 })));
    let live = stream.next().await.unwrap().unwrap();
    assert_eq!((live.seq, live.value), (1, json!({ "id": 7 })));
}
