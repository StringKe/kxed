use crate::graph_service::support::{result, single_slot, Host};
use crate::service_support::Probe;
use crate::support::DatabaseFixture;
use kxed_task::storage::TaskStore;
use kxed_task::{
    ChildKey, InstanceTrigger, MapContext, MapReport, MapTask, TaskFuture, TaskMode, TaskOptions,
    TaskOutcome, TaskSpec,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;

/// 三个 child 都要等 gate，单执行槽下同一时刻只有一个 child 在跑，其余留在存储里等领取。
#[derive(Serialize, Deserialize)]
struct Gated;

impl TaskSpec for Gated {
    type Output = MapReport;
    type Error = String;
    const KIND: u16 = 44_340;
    const IDENTITY: &'static str = "test.stored-gated";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Map;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 512;
}

impl MapTask for Gated {
    type Child = Probe;

    fn map(self, context: MapContext<Probe>) -> TaskFuture<'static, Result<(), String>> {
        Box::pin(async move {
            for child in 0..3 {
                let probe = Probe {
                    wait: true,
                    failures: 0,
                };
                context
                    .emit(ChildKey::new(child.to_string()).unwrap(), probe)
                    .await
                    .map_err(|error| error.to_string())?;
            }
            context.seal().await.map_err(|error| error.to_string())
        })
    }
}

async fn host(fixture: &DatabaseFixture, id: u32) -> Host {
    let host = Host::new(Arc::new(fixture.store.clone()), id, single_slot()).await;
    host.service.register_map::<Gated>().unwrap();
    host
}

/// drain 后本机不再领取 child：等待 child 的 root 必须随即交还，drain 只等已在跑的 child，
/// 不能空等到退出窗口超时；交还的 root 由下一个进程接着协调到终态。
#[tokio::test]
async fn a_draining_process_hands_back_a_root_that_waits_for_unclaimed_children() {
    let fixture = DatabaseFixture::new().await;
    let first = host(&fixture, 1).await;
    let task = first
        .service
        .submit(Gated, InstanceTrigger::Now, TaskOptions::new(512).unwrap())
        .await
        .unwrap();
    crate::service_support::until(|| first.children.attempts.lock().unwrap().len() == 1).await;
    let root = task.id();
    let store = fixture.store.clone();
    let children = first.children.clone();
    // 只有 root 交还之后才放行在跑的 child：修复前 root 一直持有租约，drain 必然等到窗口结束。
    let unblock = tokio::spawn(async move {
        loop {
            let record = store.inspect(root).await.unwrap().unwrap();
            if record.lease.is_none() {
                children.gate.add_permits(1);
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    });
    first
        .service
        .drain_for(Duration::from_secs(3))
        .await
        .expect("drain 只等在跑的 child，不等 root");
    unblock.await.unwrap();
    let record = fixture.store.inspect(root).await.unwrap().unwrap();
    assert!(!record.status.is_terminal(), "{:?}", record.status);
    first.service.shutdown().await.unwrap();
    let second = host(&fixture, 2).await;
    second.children.gate.add_permits(2);
    let outcome = result(&task).await;
    let TaskOutcome::Succeeded(report) = outcome.as_ref() else {
        panic!("{outcome:?}")
    };
    assert_eq!((report.accepted, report.succeeded), (3, 3));
    assert_eq!(*first.children.attempts.lock().unwrap(), vec![0]);
    assert_eq!(second.children.attempts.lock().unwrap().len(), 2);
    second.service.shutdown().await.unwrap();
}
