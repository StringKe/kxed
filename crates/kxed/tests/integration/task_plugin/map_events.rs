use super::{start_service, FacadeChild};
use kxed::prelude::*;
use kxed::task::{ChildKey, MapCtx, MapTask};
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

#[derive(Serialize, Deserialize)]
struct AnnouncingMap(u32);

#[task(max_input = 256, max_result = 256)]
impl MapTask for AnnouncingMap {
    type Child = FacadeChild;

    async fn map(self, context: &MapCtx<FacadeChild>) -> Result<(), String> {
        context
            .emit(ChildPlanned { value: self.0 })
            .await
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
    let handle = ctx.submit(AnnouncingMap(5)).await.unwrap();
    let report = handle.output().await.unwrap();
    assert_eq!(report.succeeded, 1, "{report:?}");
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while PLANNED.load(Ordering::SeqCst) != 5 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the mapper's Event reaches its handler");
    running.shutdown().await.unwrap();
}
