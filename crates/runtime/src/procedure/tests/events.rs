use super::{as_user, state};
use crate::procedure::{
    find, subscription, AppCtxPublish, EventRegistration, EventStream, SharedTopicBus, Streamed,
    TopicBus, TopicEvent, WireOutput,
};
use futures_util::future::BoxFuture;
use futures_util::StreamExt;
use kxed_core::{AppCtx, AppErr, StatusCode};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use utoipa::ToSchema;

#[derive(Clone, Debug, Deserialize, Serialize, ToSchema, garde::Validate)]
struct NoteInput {
    #[garde(range(min = 1))]
    id: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize, ToSchema)]
struct NoteChanged {
    id: u64,
}

#[subscription(name = "test.note_changed", topic = "note.{id}")]
async fn note_changed(_ctx: &AppCtx, _input: NoteInput) -> Result<Streamed<NoteChanged>, AppErr> {
    Ok(Streamed::new(futures_util::stream::pending()))
}

#[subscription(name = "test.note_renamed", topic = "note.{id}", emits = NoteChanged)]
async fn note_renamed(_ctx: &AppCtx, _input: NoteInput) -> Result<Streamed<NoteChanged>, AppErr> {
    Ok(Streamed::new(futures_util::stream::pending()))
}

#[derive(Default)]
struct Captured(Mutex<Vec<(String, String, serde_json::Value)>>);

impl TopicBus for Captured {
    fn publish(
        &self,
        _ctx: AppCtx,
        topic: String,
        event: TopicEvent,
    ) -> BoxFuture<'static, Result<usize, AppErr>> {
        self.0
            .lock()
            .unwrap()
            .push((topic, event.name, event.payload));
        Box::pin(std::future::ready(Ok(1)))
    }

    fn subscribe(
        &self,
        _ctx: AppCtx,
        _topic: String,
    ) -> BoxFuture<'static, Result<EventStream, AppErr>> {
        Box::pin(std::future::ready(Ok(
            futures_util::stream::pending().boxed()
        )))
    }
}

/// 订阅侧：立即交一条本事件与一条别的事件，后者必须在合并流里被丢掉。
struct Feeding;

impl TopicBus for Feeding {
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
                seq: 0,
                epoch: None,
                name: "NoteChanged".to_owned(),
                payload: serde_json::json!({ "id": 42 }),
            }),
            Ok(TopicEvent {
                seq: 0,
                epoch: None,
                name: "SomethingElse".to_owned(),
                payload: serde_json::json!({ "id": 7 }),
            }),
        ])
        .boxed())))
    }
}

fn published() -> (AppCtx, Arc<Captured>) {
    let state = state();
    let captured = Arc::new(Captured::default());
    state
        .insert(
            "test",
            SharedTopicBus::new(captured.clone() as Arc<dyn TopicBus>),
        )
        .unwrap();
    (as_user(&state, "ann"), captured)
}

#[test]
fn a_subscription_publishes_the_name_of_its_element_type_on_a_derived_topic() {
    let view = find("test.note_changed")
        .unwrap()
        .descriptor
        .public_view(None);
    assert_eq!(view["events"]["name"], "NoteChanged");
    assert_eq!(view["events"]["topic"], "note.{id}");
    let renamed = find("test.note_renamed")
        .unwrap()
        .descriptor
        .public_view(None);
    assert_eq!(renamed["events"]["name"], "NoteChanged");
    assert_eq!(
        find("test.session_ticks")
            .unwrap()
            .descriptor
            .public_view(None)["events"],
        serde_json::Value::Null
    );
}

#[tokio::test]
async fn publishing_looks_the_event_up_in_the_contract_and_fills_the_key_into_the_topic() {
    let (ctx, captured) = published();
    let queued = ctx
        .publish("42", NoteChanged { id: 42 })
        .await
        .expect("publish");
    assert_eq!(queued, 1);
    let captured = captured.0.lock().unwrap();
    assert_eq!(
        captured.as_slice(),
        &[(
            "note.42".to_owned(),
            "NoteChanged".to_owned(),
            serde_json::json!({"id": 42})
        )]
    );
}

#[tokio::test]
async fn publishing_without_a_declared_event_or_a_host_publisher_fails_loudly() {
    #[derive(Clone, Serialize, ToSchema)]
    struct Undeclared {
        value: u8,
    }
    let (ctx, _captured) = published();
    let unknown = ctx.publish("1", Undeclared { value: 1 }).await.unwrap_err();
    assert_eq!(unknown.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let bare = as_user(&state(), "ann");
    let missing = bare.publish("1", NoteChanged { id: 1 }).await.unwrap_err();
    assert_eq!(missing.status(), StatusCode::INTERNAL_SERVER_ERROR);
}

#[tokio::test]
async fn a_subscription_stream_carries_the_events_published_on_its_topic() {
    use crate::procedure::{CallRequest, Capabilities, Origin, Session, WireOutput};
    let state = state();
    state
        .insert(
            "test",
            SharedTopicBus::new(Arc::new(Feeding) as Arc<dyn TopicBus>),
        )
        .unwrap();
    let ctx = as_user(&state, "ann");
    let session = Session::open(
        ctx,
        Origin::Remote { client_ip: None },
        None,
        Capabilities::HTTP,
    )
    .unwrap();
    let output = session
        .call(CallRequest::new(
            "test.note_changed",
            serde_json::json!({ "id": 42 }),
        ))
        .await
        .unwrap();
    let WireOutput::Stream(mut stream) = output else {
        panic!("a subscription opens a stream");
    };
    assert_eq!(
        stream.next().await.unwrap().unwrap().value,
        serde_json::json!({ "id": 42 })
    );
}

async fn snapshot_note(_ctx: &AppCtx) -> Result<NoteChanged, AppErr> {
    Ok(NoteChanged { id: 99 })
}

#[subscription(name = "test.note_with_snapshot", topic = "note.{id}", snapshot = snapshot_note)]
async fn note_with_snapshot(
    _ctx: &AppCtx,
    _input: NoteInput,
) -> Result<Streamed<NoteChanged>, AppErr> {
    Ok(Streamed::new(futures_util::stream::pending()))
}

#[tokio::test]
async fn a_snapshot_subscription_sends_the_snapshot_before_the_stream() {
    use crate::procedure::{CallRequest, Capabilities, Origin, Session, WireOutput};
    let state = state();
    state
        .insert(
            "test",
            SharedTopicBus::new(Arc::new(Feeding) as Arc<dyn TopicBus>),
        )
        .unwrap();
    let ctx = as_user(&state, "ann");
    let session = Session::open(
        ctx,
        Origin::Remote { client_ip: None },
        None,
        Capabilities::HTTP,
    )
    .unwrap();
    let output = session
        .call(CallRequest::new(
            "test.note_with_snapshot",
            serde_json::json!({ "id": 42 }),
        ))
        .await
        .unwrap();
    let WireOutput::Stream(mut stream) = output else {
        panic!("a subscription opens a stream");
    };
    assert_eq!(
        stream.next().await.unwrap().unwrap().value,
        serde_json::json!({ "id": 99 })
    );
    assert_eq!(
        stream.next().await.unwrap().unwrap().value,
        serde_json::json!({ "id": 42 }),
        "the snapshot comes before the events merged in from the topic"
    );
}

#[test]
fn a_snapshot_subscription_says_so_in_its_description() {
    let view = find("test.note_with_snapshot")
        .unwrap()
        .descriptor
        .public_view(None);
    assert_eq!(view["events"]["snapshot"], true);
    let plain = find("test.note_changed")
        .unwrap()
        .descriptor
        .public_view(None);
    assert_eq!(plain["events"]["snapshot"], false);
}

#[test]
fn one_subscription_owns_an_event_name() {
    let descriptor = find("test.note_changed").unwrap().descriptor;
    let event: &EventRegistration = descriptor.event.as_ref().unwrap();
    assert_eq!((event.name)(), "NoteChanged");
    let _ = WireOutput::Value(serde_json::Value::Null);
}
