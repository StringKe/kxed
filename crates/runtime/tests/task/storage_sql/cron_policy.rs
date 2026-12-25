use super::cron_service::{
    cancel_idempotently, every_second, future_once, schedule_idempotently, wait_occurrences,
};
use super::service_support::{
    EVENT_LIMIT, Host, Probe, UNTESTED_LEASE, settings, settled, until_async,
};
use super::support::{DatabaseFixture, UNTESTED_DEADLINE};
use kxed_runtime::task::storage::{CronStore, TaskStoreError};
use kxed_runtime::task::{
    CronHandle, CronMisfire, CronOccurrenceCursor, CronOverlap, CronReadError, CronScheduleId,
    TaskOutcome,
};
use std::sync::Arc;
use std::time::Duration;

fn probe(wait: bool) -> Probe {
    Probe { wait, failures: 0 }
}

async fn cursor(fixture: &DatabaseFixture, id: CronScheduleId) -> Option<i64> {
    let stored = fixture.store.get_cron(id).await.unwrap();
    stored.expect("schedule is retained").next_due_unix_ms
}

async fn fired(handle: &CronHandle<Probe>) -> Vec<i64> {
    loop {
        match handle.occurrences(CronOccurrenceCursor::Start, 32).await {
            Ok(records) => {
                return records
                    .iter()
                    .map(|record| record.occurrence_id().scheduled_unix_ms())
                    .collect();
            }
            Err(CronReadError::Storage(
                TaskStoreError::Unavailable | TaskStoreError::Overloaded,
            )) => tokio::time::sleep(Duration::from_millis(10)).await,
            Err(error) => panic!("{error:?}"),
        }
    }
}

async fn paused(fixture: &DatabaseFixture) -> Host {
    let mut disabled = settings();
    disabled.scheduling_enabled = false;
    Host::with_settings(Arc::new(fixture.store.clone()), 1, disabled).await
}

/// 缺省 misfire 是 `Latest`：停机期间错过的两个 occurrence 与恢复时到期的那个合并成一次，最早触发的已是最后一个到期时刻。
#[tokio::test]
async fn a_latest_misfire_fires_only_the_newest_missed_occurrence() {
    let fixture = DatabaseFixture::new().await;
    let original = paused(&fixture).await;
    let handle = schedule_idempotently(&original.service, every_second(), probe(false)).await;
    let first = cursor(&fixture, handle.id()).await.unwrap();
    original.service.shutdown().await.unwrap();
    until_async(async || fixture.store.clock_unix_ms().await.unwrap() >= first + 2_100).await;
    let restarted = Host::new(Arc::new(fixture.reconnect().await), 2).await;
    let recovered = restarted
        .service
        .lookup_cron::<Probe>(handle.id())
        .await
        .unwrap();
    let records = wait_occurrences(&recovered, 1).await;
    cancel_idempotently(&recovered).await;
    let earliest = records[0].occurrence_id().scheduled_unix_ms();
    assert!(
        earliest >= first + 2_000,
        "missed occurrences {first} and {} must merge into the newest one, fired {earliest}",
        first + 1_000
    );
    for occurrence in &records {
        let outcome = tokio::time::timeout(EVENT_LIMIT, settled(occurrence.handle()))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded((2, 0)));
    }
    restarted.service.shutdown().await.unwrap();
}

/// 同一个一次性时刻：`CatchUp` 恢复后补跑，`Skip` 落后超过宽限期就跳过并耗尽，不留 occurrence。
#[tokio::test]
async fn a_skip_misfire_drops_an_occurrence_later_than_the_grace() {
    let fixture = DatabaseFixture::new().await;
    let original = paused(&fixture).await;
    let once = future_once(&fixture).await;
    let skip = once.clone().with_misfire(CronMisfire::Skip);
    let skipping = schedule_idempotently(&original.service, skip, probe(false)).await;
    let catch_up = once.with_misfire(CronMisfire::CatchUp);
    let catching_up = schedule_idempotently(&original.service, catch_up, probe(false)).await;
    assert_ne!(skipping.id(), catching_up.id());
    let due = cursor(&fixture, skipping.id()).await.unwrap();
    original.service.shutdown().await.unwrap();
    until_async(async || fixture.store.clock_unix_ms().await.unwrap() >= due + 1_500).await;
    let mut late = settings();
    late.cron_misfire_grace = Duration::from_millis(500);
    let restarted = Host::with_settings(Arc::new(fixture.reconnect().await), 2, late).await;
    let caught_up = restarted
        .service
        .lookup_cron::<Probe>(catching_up.id())
        .await
        .unwrap();
    let records = wait_occurrences(&caught_up, 1).await;
    assert_eq!(records[0].occurrence_id().scheduled_unix_ms(), due);
    until_async(async || cursor(&fixture, skipping.id()).await.is_none()).await;
    let skipped = restarted
        .service
        .lookup_cron::<Probe>(skipping.id())
        .await
        .unwrap();
    assert!(fired(&skipped).await.is_empty());
    restarted.service.shutdown().await.unwrap();
}

/// 上一次 occurrence 未结束时，`Skip` 让游标越过到期的 occurrence 而不触发，`Queue` 让游标停住，结束后按原时刻补上。
#[tokio::test]
async fn overlap_skip_and_queue_hold_back_occurrences_while_the_previous_one_runs() {
    let fixture = DatabaseFixture::new().await;
    // 阻塞中的 occurrence 持续续租，放宽租期与控制超时避免无关超时。
    let mut config = settings();
    config.storage_lease_duration = UNTESTED_LEASE;
    config.control_timeout = Some(UNTESTED_DEADLINE);
    let host = Host::with_settings(Arc::new(fixture.store.clone()), 1, config).await;
    let mut handles = Vec::new();
    for overlap in [CronOverlap::Skip, CronOverlap::Queue, CronOverlap::Allow] {
        let schedule = every_second()
            .with_overlap(overlap)
            .with_misfire(CronMisfire::CatchUp);
        let handle = host.service.schedule_cron(schedule, probe(true));
        handles.push(handle.await.unwrap());
    }
    let [skip, queue, witness] = &handles[..] else {
        unreachable!()
    };
    let skip_first = wait_occurrences(skip, 1).await[0]
        .occurrence_id()
        .scheduled_unix_ms();
    let queue_first = wait_occurrences(queue, 1).await[0]
        .occurrence_id()
        .scheduled_unix_ms();

    until_async(async || {
        cursor(&fixture, skip.id())
            .await
            .is_some_and(|next| next > skip_first + 1_000)
    })
    .await;
    assert_eq!(fired(skip).await, vec![skip_first]);

    // 扫描按游标升序处理：见证计划接纳晚于 queue 游标的 occurrence 的那一轮，已先处理过 queue。
    until_async(async || {
        fired(witness)
            .await
            .last()
            .is_some_and(|last| *last >= queue_first + 2_000)
    })
    .await;
    assert_eq!(fired(queue).await, vec![queue_first]);
    assert_eq!(
        cursor(&fixture, queue.id()).await,
        Some(queue_first + 1_000)
    );

    host.state.gate.add_permits(4_096);
    let queued = wait_occurrences(queue, 2).await;
    assert_eq!(
        queued[1].occurrence_id().scheduled_unix_ms(),
        queue_first + 1_000
    );
    for handle in &handles {
        handle.cancel().await.unwrap();
    }
    host.state.gate.add_permits(4_096);
    host.service.shutdown().await.unwrap();
}
