use super::container::Engine;
use super::{jump, start};
use crate::service_support::{
    settings, settled, until_async, Host, Probe, EVENT_LIMIT, UNTESTED_LEASE,
};
use kxed_runtime::task::storage::{CronStore, SqlTaskStore, TaskStore, TaskStoreError};
use kxed_runtime::task::{
    CronHandle, CronMisfire, CronOccurrenceCursor, CronReadError, CronSchedule, CronScheduleId,
    TaskOutcome,
};
use std::sync::Arc;

/// 每 10 分钟一次：两次前跳都远小于 TiDB 能承受的跨度，半个周期又远大于 `cron_misfire_grace` 的 60 秒。
const PERIOD_MS: i64 = 600_000;
/// 第二次前跳落在下一个触发点之后的秒数，在缺省宽限期之内。
const WITHIN_GRACE_MS: i64 = 5_000;

fn every_ten_minutes() -> CronSchedule {
    CronSchedule::parse("0 */10 * * * *").unwrap()
}

async fn cursor(store: &SqlTaskStore, id: CronScheduleId) -> Option<i64> {
    let stored = store.get_cron(id).await.unwrap();
    stored.expect("schedule is retained").next_due_unix_ms
}

/// 已接纳的 occurrence 的计划时刻，升序；存储的瞬时失败按合同重读。
async fn scheduled(store: &SqlTaskStore, handle: &CronHandle<Probe>) -> Vec<i64> {
    let mut read = None;
    until_async(
        async || match handle.occurrences(CronOccurrenceCursor::Start, 32).await {
            Ok(records) => {
                read = Some(records);
                true
            }
            Err(CronReadError::Storage(
                TaskStoreError::Unavailable | TaskStoreError::Overloaded,
            )) => false,
            Err(error) => panic!("{error:?}"),
        },
    )
    .await;
    let records = read.unwrap();
    for record in &records {
        let Ok(outcome) = tokio::time::timeout(EVENT_LIMIT, settled(record.handle())).await else {
            let stored = store.get(record.task_id()).await.unwrap();
            let stored = stored.map(|task| (task.status, task.lease.map(|lease| lease.generation)));
            panic!(
                "occurrence {:?} did not settle: {stored:?}",
                record.occurrence_id()
            );
        };
        let outcome = outcome.unwrap();
        assert!(matches!(outcome.as_ref(), TaskOutcome::Succeeded(_)));
    }
    let mut times: Vec<i64> = records
        .iter()
        .map(|record| record.occurrence_id().scheduled_unix_ms())
        .collect();
    times.sort_unstable();
    times
}

/// 把服务器墙钟拨到 `target`（存储时钟毫秒），返回新的绝对偏移秒数；向上取整，落点不早于 `target`。
async fn jump_to(
    server: &super::container::FakeClockDatabase,
    fixture: &crate::support::DatabaseFixture,
    store: &SqlTaskStore,
    offset_secs: i64,
    target: i64,
) -> i64 {
    let now = store.clock_unix_ms().await.unwrap();
    let offset = offset_secs + (target - now).div_euclid(1_000) + 1;
    jump(server, fixture, store, offset).await;
    offset
}

/// 服务器墙钟前跳越过 3 个半周期：`CatchUp` 逐个补跑 4 个积压，`Latest` 只触发最后一个，`Skip` 落后超过宽限期一个也不触发；三者的游标都移到下一个触发点。再前跳到那个触发点之后、宽限期之内，三种策略都照常触发它。
pub(super) async fn a_forward_jump_over_missed_periods_fires_each_misfire_policy_by_contract(
    engine: Engine,
) {
    let (server, fixture, other) = start(engine).await;
    let mut paused = settings();
    paused.scheduling_enabled = false;
    let producer = Host::with_settings(Arc::new(fixture.store.clone()), 1, paused).await;
    let mut ids = Vec::new();
    for misfire in [CronMisfire::Latest, CronMisfire::CatchUp, CronMisfire::Skip] {
        let schedule = every_ten_minutes().with_misfire(misfire);
        let probe = Probe {
            wait: false,
            failures: 0,
        };
        let handle = producer.service.schedule_cron(schedule, probe).await;
        ids.push(handle.unwrap().id());
    }
    let first = cursor(&other, ids[0]).await.unwrap();
    for id in &ids {
        assert_eq!(cursor(&other, *id).await, Some(first));
    }
    producer.service.shutdown().await.unwrap();

    let target = first + 3 * PERIOD_MS + PERIOD_MS / 2;
    let offset = jump_to(&server, &fixture, &other, 0, target).await;
    let mut config = settings();
    config.result_ttl = UNTESTED_LEASE;
    let host = Host::with_settings(Arc::new(fixture.reconnect().await), 2, config).await;
    let mut handles = Vec::new();
    for id in &ids {
        handles.push(host.service.lookup_cron::<Probe>(*id).await.unwrap());
    }
    let [latest, catch_up, skip] = &handles[..] else {
        unreachable!()
    };
    let next = first + 4 * PERIOD_MS;
    until_async(async || {
        let mut advanced = true;
        for id in &ids {
            advanced &= cursor(&other, *id).await == Some(next);
        }
        advanced
    })
    .await;
    let missed: Vec<i64> = (0..4).map(|n| first + n * PERIOD_MS).collect();
    assert_eq!(scheduled(&other, catch_up).await, missed);
    assert_eq!(scheduled(&other, latest).await, vec![first + 3 * PERIOD_MS]);
    assert!(scheduled(&other, skip).await.is_empty());

    jump_to(&server, &fixture, &other, offset, next + WITHIN_GRACE_MS).await;
    until_async(async || {
        let mut advanced = true;
        for id in &ids {
            advanced &= cursor(&other, *id).await == Some(next + PERIOD_MS);
        }
        advanced
    })
    .await;
    let mut caught_up = missed;
    caught_up.push(next);
    assert_eq!(scheduled(&other, catch_up).await, caught_up);
    assert_eq!(
        scheduled(&other, latest).await,
        vec![first + 3 * PERIOD_MS, next]
    );
    assert_eq!(scheduled(&other, skip).await, vec![next]);
    for handle in &handles {
        handle.cancel().await.unwrap();
    }
    host.service.shutdown().await.unwrap();
}
