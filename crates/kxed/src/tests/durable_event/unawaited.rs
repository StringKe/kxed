//! 没有 `.await` 就丢弃的发布不会悄悄消失：写一条带事件名的 warn；轮询过的发布被丢弃时不写。

use crate::protocol::support::Capture;
use crate::{event, AppCtx};
use kxed_core::plugin::AppState;
use kxed_runtime::event::AppCtxEvent;

#[event]
struct Unawaited {
    n: u64,
}

#[test]
fn an_emit_dropped_without_await_warns_with_the_event_name() {
    let (capture, events) = Capture::new();
    tracing::subscriber::with_default(capture, || {
        kxed_core::testing::pin_callsite_interest();
        let app = AppCtx::new(AppState::default());
        drop(app.emit(Unawaited { n: 1 }));
    });
    let events = events.lock();
    let warned: Vec<_> = events
        .iter()
        .filter(|event| event.level == tracing::Level::WARN)
        .collect();
    assert_eq!(warned.len(), 1, "{events:?}");
    let fields = &warned[0].fields;
    assert_eq!(
        fields.get("event_name").map(String::as_str),
        Some("Unawaited")
    );
    assert!(
        fields
            .get("message")
            .is_some_and(|message| message.contains("not published")),
        "{fields:?}"
    );
}

#[tokio::test]
async fn an_awaited_emit_does_not_warn() {
    let (capture, events) = Capture::new();
    let _guard = tracing::subscriber::set_default(capture);
    kxed_core::testing::pin_callsite_interest();
    let app = AppCtx::new(AppState::default());
    let outcome = app.emit(Unawaited { n: 2 }).await;
    assert!(outcome.is_err(), "no EventService is installed");
    let warned = events
        .lock()
        .iter()
        .filter(|event| event.level == tracing::Level::WARN)
        .count();
    assert_eq!(warned, 0);
}
