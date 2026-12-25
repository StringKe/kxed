use super::{future_once, schedule_idempotently, wait_occurrences};
use crate::service_support::{EVENT_LIMIT, Host, ProbeState, settled};
use crate::support::DatabaseFixture;
use kxed_core::AppCtxAccess as _;
use kxed_runtime::task::storage::{CronOccurrenceQuery, CronStore, TaskStore};
use kxed_runtime::task::{NormalTask, RetryPolicy, TaskCtx, TaskMode, TaskOutcome, TaskSpec};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;

/// Cron 触发沿用任务声明的 `RETRY` 策略；按 handler 实际运行次数判定首轮失败与次轮成功，3 次上限为慢库租约接管预留余量。
#[derive(Clone, Serialize, Deserialize)]
struct RetriedProbe;

impl TaskSpec for RetriedProbe {
    type Output = (u32, u32);
    type Error = String;
    const KEY: u64 = 44_302;
    const NAME: &'static str = "test.stored-probe.retried";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
    const RETRY: RetryPolicy = RetryPolicy::fixed(3, Duration::from_millis(30)).idempotent();
}

impl NormalTask for RetriedProbe {
    async fn run(self, ctx: &TaskCtx) -> Result<(u32, u32), String> {
        let state = ctx
            .app()
            .state::<ProbeState>()
            .expect("execution host state");
        let executions = {
            let mut attempts = state.attempts.lock().unwrap();
            attempts.push(ctx.attempt());
            attempts.len()
        };
        if executions == 1 {
            return Err("the first execution fails".to_owned());
        }
        Ok((state.host, ctx.attempt()))
    }
}

#[tokio::test]
async fn cron_retry_derives_its_idempotency_key_and_exhausted_schedules_remain_queryable() {
    let fixture = DatabaseFixture::new().await;
    let host = Host::new(Arc::new(fixture.store.clone()), 1).await;
    host.service.register_normal::<RetriedProbe>().unwrap();
    let expression = future_once(&fixture).await;
    let schedule = schedule_idempotently(&host.service, expression.clone(), RetriedProbe).await;
    let occurrences = wait_occurrences(&schedule, 1).await;
    let result = tokio::time::timeout(EVENT_LIMIT, settled(occurrences[0].handle()))
        .await
        .unwrap()
        .unwrap();
    let attempts = host.state.attempts.lock().unwrap().clone();
    let [failed, succeeded] = attempts[..] else {
        panic!("one failed and one successful execution, got attempts {attempts:?}")
    };
    assert!(failed < succeeded, "{attempts:?}");
    assert_eq!(result.as_ref(), &TaskOutcome::Succeeded((1, succeeded)));
    let stored = fixture
        .store
        .get_cron(schedule.id())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.next_due_unix_ms, None);
    assert!(!stored.cancelled);
    let repeated = schedule_idempotently(&host.service, expression, RetriedProbe).await;
    assert_eq!(repeated.id(), schedule.id());
    assert_eq!(
        fixture
            .store
            .cron_occurrences(CronOccurrenceQuery {
                id: schedule.id(),
                incarnation: stored.incarnation,
                after: None,
                limit: 32,
            })
            .await
            .unwrap()
            .len(),
        1
    );
    assert!(
        fixture
            .store
            .get(occurrences[0].task_id())
            .await
            .unwrap()
            .unwrap()
            .status
            .is_terminal()
    );
    host.service.shutdown().await.unwrap();
}
