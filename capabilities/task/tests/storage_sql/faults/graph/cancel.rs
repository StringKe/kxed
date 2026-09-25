use super::super::FaultStore;
use crate::graph_service::support::{result, single_slot, Host};
use crate::service_support::Probe;
use crate::support::DatabaseFixture;
use kxed_task::{
    ChildKey, InstanceTrigger, MapContext, MapReport, MapTask, TaskFuture, TaskMode, TaskOptions,
    TaskOutcome, TaskSpec,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::Ordering;
use std::time::Duration;

/// mapper 给第一次 emit 设了很短的超时；超时丢弃 future 时存储已经提交了这个 child。
#[derive(Serialize, Deserialize)]
struct Hasty;

impl TaskSpec for Hasty {
    type Output = MapReport;
    type Error = String;
    const KIND: u16 = 44_330;
    const IDENTITY: &'static str = "test.stored-hasty";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Map;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 512;
}

fn probe() -> Probe {
    Probe {
        wait: false,
        failures: 0,
    }
}

impl MapTask for Hasty {
    type Child = Probe;

    fn map(self, context: MapContext<Probe>) -> TaskFuture<'static, Result<(), String>> {
        Box::pin(async move {
            let first = context.emit(ChildKey::new("0").unwrap(), probe());
            if tokio::time::timeout(Duration::from_millis(20), first)
                .await
                .is_ok()
            {
                return Err("the held append reply must outlast the timeout".into());
            }
            context
                .emit(ChildKey::new("1").unwrap(), probe())
                .await
                .map_err(|error| error.to_string())?;
            context.seal().await.map_err(|error| error.to_string())
        })
    }
}

#[tokio::test]
async fn an_emit_dropped_after_its_append_committed_keeps_the_mapper_consistent() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store.hold_child_reply_millis.store(300, Ordering::Release);
    let host = Host::new(store.clone(), 1, single_slot()).await;
    host.service.register_map::<Hasty>().unwrap();
    let task = host
        .service
        .submit(Hasty, InstanceTrigger::Now, TaskOptions::new(512).unwrap())
        .await
        .unwrap();
    let outcome = result(&task).await;
    let TaskOutcome::Succeeded(report) = outcome.as_ref() else {
        panic!("{outcome:?}")
    };
    assert_eq!((report.accepted, report.succeeded), (2, 2));
    host.service.shutdown().await.unwrap();
}
