use super::container::Engine;
use super::{jump, start};
use crate::service_support::{settled, until_async, Host, Probe, EVENT_LIMIT};
use kxed_task::storage::TaskStore;
use kxed_task::TaskOutcome;
use std::sync::Arc;
use std::time::Duration;

/// 远长于领取轮询，领到之后到点之前有足够的窗口观察 handler 还没运行。
const DELAY: Duration = Duration::from_secs(5);
/// 领到之后再看一次的间隔，短于 `DELAY`。
const RECHECK: Duration = Duration::from_secs(1);

/// 服务器墙钟超前本机 10 分钟：delay 任务的 due 按提交方本机时钟写入，存储时钟下立即可领；
/// 领到它的执行端仍按本机时钟等满 delay，到点之前 handler 不运行，之后照常成功一次。
pub(super) async fn a_delayed_task_claimed_under_a_leading_storage_clock_runs_no_earlier_than_its_delay(
    engine: Engine,
) {
    let (server, fixture, other) = start(engine).await;
    jump(&server, &fixture, &other, 600).await;
    let host = Host::new(Arc::new(fixture.reconnect().await), 1).await;
    let probe = Probe {
        wait: false,
        failures: 0,
    };
    let submit = host.service.submit(probe).after(DELAY).max_result(128);
    let handle = submit.await.unwrap();
    until_async(async || {
        let stored = other.get(handle.id()).await.unwrap();
        stored.is_some_and(|task| task.lease.is_some())
    })
    .await;
    assert!(host.state.attempts.lock().unwrap().is_empty());
    tokio::time::sleep(RECHECK).await;
    assert!(
        host.state.attempts.lock().unwrap().is_empty(),
        "the delayed Task ran before its delay elapsed on the submitting host's clock"
    );
    let outcome = tokio::time::timeout(EVENT_LIMIT, settled(&handle))
        .await
        .expect("the delayed Task settles after its delay")
        .unwrap();
    assert!(matches!(outcome.as_ref(), TaskOutcome::Succeeded(_)));
    assert_eq!(*host.state.attempts.lock().unwrap(), vec![0]);
    host.service.shutdown().await.unwrap();
}
