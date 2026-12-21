use super::*;
use crate::audit::within_request;
use crate::execution::{within_execution_origin, ExecutionOrigin};
use crate::plugin::AppState;
use parking_lot::Mutex;
use std::sync::Arc;

#[derive(Default)]
struct RecordingEmitter {
    seen: Mutex<Vec<EventEnvelope>>,
}

impl RecordingEmitter {
    fn snapshot(&self) -> Vec<EventEnvelope> {
        self.seen.lock().clone()
    }
}

impl EventEmitter for RecordingEmitter {
    fn emit<'a>(&'a self, envelope: EventEnvelope) -> EventEmitFuture<'a> {
        self.seen.lock().push(envelope);
        Box::pin(async { Ok(()) })
    }
}

#[tokio::test]
async fn event_bus_propagates_correlation_causation_and_blocks_amplification_loops() {
    let recorder = Arc::new(RecordingEmitter::default());
    let bus = PluginEventBus::new(recorder.clone()).with_max_hops(2);

    // 请求作用域内根事件自动继承 request_id，hop_count = 0。
    within_request(crate::RequestContext::for_audit("req-100"), async {
        bus.emit(
            "identity.user.created",
            &serde_json::json!({"user_id": "1"}),
        )
        .await
        .unwrap();
    })
    .await;

    let first = recorder.snapshot().remove(0);
    assert_eq!(first.name, "identity.user.created");
    assert_eq!(first.meta.correlation_id.as_deref(), Some("req-100"));
    assert_eq!(first.meta.causation_id.as_deref(), Some("req-100"));
    assert_eq!(first.meta.hop_count, 0);
    assert_eq!(first.meta.delivery, EventDeliveryMode::All);
    assert!(uuid::Uuid::try_parse(&first.meta.event_id).is_ok());

    // 消费者在事件因果链内派发下游事件：hop_count = 1，保留原 correlation_id，causation_id 指向父事件。
    let hop1_causation = EventCausation::from_envelope(&first);
    within_event_causation(hop1_causation, async {
        bus.emit("audit.record.appended", &serde_json::json!({"ok": true}))
            .await
            .unwrap();
    })
    .await;

    let second = recorder.snapshot().remove(1);
    assert_eq!(second.meta.correlation_id.as_deref(), Some("req-100"));
    assert_eq!(
        second.meta.causation_id.as_deref(),
        Some(first.meta.event_id.as_str())
    );
    assert_eq!(second.meta.hop_count, 1);

    // 达到上限（hop = 2）放行，超过上限（hop = 3 > 2）必须拦截防循环放大。
    let hop2_causation = EventCausation::from_envelope(&second);
    within_event_causation(hop2_causation, async {
        bus.emit("notify.sent", &serde_json::json!({}))
            .await
            .unwrap();
    })
    .await;
    let third = recorder.snapshot().remove(2);
    assert_eq!(third.meta.hop_count, 2);

    let hop3_causation = EventCausation::from_envelope(&third);
    let rejected = within_event_causation(hop3_causation, async {
        bus.emit("loop.again", &serde_json::json!({})).await
    })
    .await
    .unwrap_err();
    assert!(
        matches!(
            rejected,
            EventEmitError::HopLimitExceeded {
                hop: 3,
                max_hops: 2,
                ..
            }
        ),
        "{rejected:?}"
    );
    assert_eq!(recorder.snapshot().len(), 3);
}

#[tokio::test]
async fn pending_events_dispatch_only_after_explicit_commit_and_reject_empty_names() {
    let recorder = Arc::new(RecordingEmitter::default());
    let bus = PluginEventBus::new(recorder.clone());

    let mut pending = PendingEvents::new();
    assert!(pending.is_empty());
    pending
        .push_event("identity.session.revoked", &serde_json::json!({"count": 2}))
        .unwrap();
    let mut extra = PendingEvents::new();
    extra
        .push_event(
            "identity.user.deleted",
            &serde_json::json!({"user_id": "9"}),
        )
        .unwrap();
    pending.extend_from(extra);
    assert_eq!(pending.len(), 2);

    // 事务未提交前尚未有任何事件发出。
    assert!(recorder.snapshot().is_empty());

    let dispatched = pending.dispatch(&bus).await.unwrap();
    assert_eq!(dispatched, 2);
    let seen = recorder.snapshot();
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[0].name, "identity.session.revoked");
    assert_eq!(seen[1].name, "identity.user.deleted");

    assert_eq!(
        EventEnvelope::new("   ", serde_json::json!({})).unwrap_err(),
        EventEmitError::EmptyName
    );
}

#[tokio::test]
async fn event_handler_execution_origin_bumps_hop_and_state_round_trips() {
    let recorder = Arc::new(RecordingEmitter::default());
    let bus = PluginEventBus::new(recorder.clone());
    let state = AppState::default();
    state.insert("event_plugin", bus).unwrap();

    let installed = PluginEventBus::from_state(&state).unwrap();
    within_execution_origin(ExecutionOrigin::EventHandler, async {
        installed
            .emit_json("settings.updated", serde_json::json!({"key": "signup"}))
            .await
            .unwrap();
    })
    .await;

    let seen = recorder.snapshot();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].meta.hop_count, 1);

    // 向前兼容反序列化：仅含 name 的精简 JSON 也能正常解出带默认 meta 的信封。
    let decoded: EventEnvelope = serde_json::from_str(r#"{"name":"legacy.evt"}"#).unwrap();
    assert_eq!(decoded.name, "legacy.evt");
    assert_eq!(decoded.meta.hop_count, 0);
    assert_eq!(decoded.meta.delivery, EventDeliveryMode::All);

    // noop 总线应静默接受合法事件。
    PluginEventBus::noop()
        .emit_json("noop.evt", serde_json::json!({}))
        .await
        .unwrap();
}
