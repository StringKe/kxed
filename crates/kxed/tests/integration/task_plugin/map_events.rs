use super::{options, start_service, FacadeChild};
use kxed::prelude::*;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

static PLANNED: AtomicU32 = AtomicU32::new(0);

#[event]
struct ChildPlanned {
    value: u32,
}

#[on(ChildPlanned)]
async fn observe(event: ChildPlanned) {
    PLANNED.fetch_add(event.value, Ordering::SeqCst);
}

#[task(
    mode = "map",
    child = FacadeChild,
    error = String,
    max_input = 256,
    max_result = 256
)]
struct AnnouncingMap(u32);

impl MapTask for AnnouncingMap {
    type Child = FacadeChild;

    async fn map(self, context: &MapCtx<Self::Child>) -> Result<(), Self::Error> {
        context
            .emit(ChildPlanned { value: self.0 })
            .map_err(|error| format!("{error:?}"))?;
        context
            .emit_child(ChildKey::new("one").unwrap(), FacadeChild(self.0))
            .await
            .map_err(|error| error.to_string())?;
        context.seal().await.map_err(|error| error.to_string())
    }
}

/// mapper 在同一个 `MapCtx` 上既发布 Event 又接纳 child：`emit` 落到 `AppCtxEvents`，child 走 `emit_child`。
#[tokio::test]
async fn a_mapper_publishes_events_and_admits_children_on_the_same_context() {
    let (running, ctx) = start_service().await;
    let handle = ctx.submit(AnnouncingMap(5), options()).await.unwrap();
    let outcome = handle.result().await.unwrap();
    assert!(
        matches!(outcome.as_ref(), TaskOutcome::Succeeded(report) if report.succeeded == 1),
        "{outcome:?}"
    );
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while PLANNED.load(Ordering::SeqCst) != 5 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the mapper's Event reaches its handler");
    running.shutdown().await.unwrap();
}
