use super::super::service_support::{settings, Probe, ProbeState};
use super::support::{Host, Stages};
use super::{options, until, DatabaseFixture, InstanceTrigger};
use kxed_task::{ChildKey, MapContext, MapReport, MapTask, TaskFuture, TaskMode, TaskSpec};
use serde::{Deserialize, Serialize};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

#[derive(Serialize, Deserialize)]
struct WakeGraph;

impl TaskSpec for WakeGraph {
    type Output = MapReport;
    type Error = String;
    const KIND: u16 = 44_312;
    const IDENTITY: &'static str = "test.stored-graph-wake";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Map;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 512;
}

impl MapTask for WakeGraph {
    type Child = Probe;

    fn map(self, context: MapContext<Probe>) -> TaskFuture<'static, Result<(), String>> {
        Box::pin(async move {
            let app = context.task().app();
            let stages = app.state::<Stages>().unwrap();
            let state = app.state::<ProbeState>().unwrap();
            stages.maps.fetch_add(1, Ordering::AcqRel);
            state.gate.acquire().await.unwrap().forget();
            context
                .emit(
                    ChildKey::new("child").unwrap(),
                    Probe {
                        wait: false,
                        failures: 0,
                    },
                )
                .await
                .map_err(|error| error.to_string())?;
            std::future::pending().await
        })
    }
}

#[tokio::test]
async fn admitted_graph_child_wakes_an_idle_local_executor_before_the_next_poll() {
    let fixture = DatabaseFixture::new().await;
    let mut settings = settings();
    settings.storage_poll_interval = Duration::from_secs(5);
    settings.storage_lease_duration = Duration::from_secs(30);
    let host = Host::new(Arc::new(fixture.store.clone()), 1, settings).await;
    host.service.register_map::<WakeGraph>().unwrap();
    let root = host
        .service
        .submit(WakeGraph, InstanceTrigger::Now, options())
        .await
        .unwrap();
    until(|| host.stages.maps.load(Ordering::Acquire) == 1).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    host.children.gate.add_permits(1);
    let completed = tokio::time::timeout(Duration::from_secs(2), async {
        until(|| host.children.finished.load(Ordering::Acquire) == 1).await;
    })
    .await;
    root.cancel().await.unwrap();
    host.service.shutdown().await.unwrap();
    assert!(completed.is_ok(), "图子任务接纳后仍在等待存储轮询");
}
