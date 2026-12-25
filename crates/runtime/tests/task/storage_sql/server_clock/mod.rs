use super::service_support::{EVENT_LIMIT, Host, Probe, settings, settled, until_async};
use super::storage_contract::{advance, occurrences, schedule};
use super::support::{DatabaseFixture, admission, claim};
use bytes::Bytes;
use container::{Engine, FakeClockDatabase};
use kxed_core::AppErr;
use kxed_runtime::task::storage::{CronScan, CronStore, SqlTaskStore, TaskClaim, TaskStore};
use kxed_runtime::task::{TaskLookupError, TaskOutcome, TaskStatus};
use sea_orm::ConnectionTrait;
use std::sync::Arc;
use std::time::Duration;

mod container;
mod delay;
mod misfire;

use delay::a_delayed_task_claimed_under_a_leading_storage_clock_runs_no_earlier_than_its_delay;
use misfire::a_forward_jump_over_missed_periods_fires_each_misfire_policy_by_contract;

const LEASE: Duration = Duration::from_secs(60);
const RETENTION: Duration = Duration::from_secs(60);
const RESULT_TTL: Duration = Duration::from_secs(300);
const PRUNE_LIMIT: usize = 64;

fn leased(owner: u8) -> TaskClaim {
    TaskClaim {
        lease_for: LEASE,
        ..claim(owner)
    }
}

async fn start(engine: Engine) -> (FakeClockDatabase, DatabaseFixture, SqlTaskStore) {
    let server = FakeClockDatabase::start(engine).await;
    let fixture = DatabaseFixture::at(server.url.clone(), tempfile::tempdir().unwrap()).await;
    let other = fixture.reconnect().await;
    fixture
        .database
        .execute_unprepared("CREATE TABLE IF NOT EXISTS kxed_clock_probe (n BIGINT)")
        .await
        .unwrap();
    (server, fixture, other)
}

/// 跳变经存储时钟可见之后才断言，偏移文件的写入与服务器读取之间没有顺序保证。
/// TiDB 的 schema 有效期按本机墙钟计，前跳超过 lease 后到下一次 schema 重载之前写事务提交返回 8027，所以再等一次写入成功才继续。
async fn jump(
    server: &FakeClockDatabase,
    fixture: &DatabaseFixture,
    store: &SqlTaskStore,
    offset_secs: i64,
) {
    let before = store.clock().await.unwrap();
    let moved = server.jump_to(offset_secs) * 1_000 / 2;
    until_async(async || {
        let now = store
            .clock()
            .await
            .expect("the server keeps serving across the clock jump");
        if moved > 0 {
            now - before >= moved
        } else {
            now - before <= moved
        }
    })
    .await;
    until_async(async || {
        let probe = "INSERT INTO kxed_clock_probe (n) VALUES (1)";
        fixture.database.execute_unprepared(probe).await.is_ok()
    })
    .await;
}

/// 服务器墙钟前跳越过租期：另一 owner 恰好接管一次，初始 owner 的续租与结算均被 generation 拒绝。
async fn a_forward_jump_past_the_lease_hands_over_exactly_once(engine: Engine) {
    let (server, fixture, other) = start(engine).await;
    let task = admission();
    fixture.store.admit(task.clone()).await.unwrap();
    let initial = fixture.store.claim(leased(1)).await.unwrap();
    let initial = initial[0].lease.unwrap();
    assert!(other.claim(leased(2)).await.unwrap().is_empty());
    jump(&server, &fixture, &other, 2 * LEASE.as_secs() as i64).await;
    let taken = other.claim(leased(2)).await.unwrap();
    assert_eq!(taken.len(), 1);
    let new = taken[0].lease.unwrap();
    assert!(new.generation > initial.generation);
    assert!(other.claim(leased(3)).await.unwrap().is_empty());
    let result = Bytes::from_static(b"done");
    assert!(!fixture.store.renew(initial, LEASE).await.unwrap());
    let stale = fixture
        .store
        .finish(initial, TaskStatus::Succeeded, result.clone(), RETENTION);
    assert!(!stale.await.unwrap());
    let current = other.finish(new, TaskStatus::Succeeded, result, RETENTION);
    assert!(current.await.unwrap());
    let stored = other.get(task.id).await.unwrap().unwrap();
    assert_eq!(stored.status, TaskStatus::Succeeded);
}

/// 服务器墙钟后跳：仍在租期内的记录不会被提前接管，已推进的 Cron 游标不会再触发同一次 occurrence。
async fn a_backward_jump_neither_takes_over_early_nor_repeats_cron(engine: Engine) {
    let (server, fixture, other) = start(engine).await;
    let now = fixture.store.clock_unix_ms().await.unwrap();
    let record = fixture.store.register_cron(schedule(now)).await.unwrap();
    let next = Some(now + LEASE.as_millis() as i64);
    assert!(
        fixture
            .store
            .advance_cron(advance(&record, next))
            .await
            .unwrap()
    );
    fixture.store.admit(admission()).await.unwrap();
    let held = fixture.store.claim(leased(1)).await.unwrap();
    let held = held[0].lease.unwrap();
    jump(&server, &fixture, &other, -3_600).await;
    assert!(other.claim(leased(2)).await.unwrap().is_empty());
    assert!(fixture.store.renew(held, LEASE).await.unwrap());
    assert!(other.claim(leased(2)).await.unwrap().is_empty());
    assert!(!other.advance_cron(advance(&record, next)).await.unwrap());
    let scan = CronScan {
        declarations: vec![record.admission.task_type.clone()],
        limit: 1,
        excluded: Vec::new(),
    };
    assert!(other.scan_cron(scan).await.unwrap().schedules.is_empty());
    let recorded = other.cron_occurrences(occurrences(&record)).await.unwrap();
    assert_eq!(recorded.len(), 1);
}

fn status_of(error: impl Into<AppErr>) -> u16 {
    error.into().status().as_u16()
}

/// 服务器墙钟前跳越过 `result_ttl`：宽限期内读成 410，回收参数下不删除；越过宽限期后回收删除，读成 404。
async fn a_forward_jump_past_the_result_ttl_reads_gone_then_not_found(engine: Engine) {
    let (server, fixture, other) = start(engine).await;
    let mut configured = settings();
    configured.result_ttl = RESULT_TTL;
    let host = Host::with_settings(Arc::new(fixture.store.clone()), 1, configured).await;
    let probe = Probe {
        wait: false,
        failures: 0,
    };
    let handle = host.service.submit(probe).max_result(128).await.unwrap();
    let outcome = tokio::time::timeout(EVENT_LIMIT, settled(&handle))
        .await
        .expect("the Task settles before the clock jumps")
        .unwrap();
    assert!(matches!(outcome.as_ref(), TaskOutcome::Succeeded(_)));
    let ttl = RESULT_TTL.as_secs() as i64;
    jump(&server, &fixture, &other, ttl + 100).await;
    let lookup = host
        .service
        .lookup_task::<Probe>(handle.id())
        .await
        .unwrap_err();
    assert!(matches!(lookup, TaskLookupError::Expired), "{lookup:?}");
    assert_eq!(status_of(lookup), 410);
    assert_eq!(other.prune(PRUNE_LIMIT, RESULT_TTL).await.unwrap(), 0);
    jump(&server, &fixture, &other, ttl * 2 + 100).await;
    until_async(async || {
        other.prune(PRUNE_LIMIT, RESULT_TTL).await.unwrap();
        matches!(
            host.service.lookup_task::<Probe>(handle.id()).await,
            Err(TaskLookupError::NotFound)
        )
    })
    .await;
    let lookup = host
        .service
        .lookup_task::<Probe>(handle.id())
        .await
        .unwrap_err();
    assert_eq!(status_of(lookup), 404);
    host.service.shutdown().await.unwrap();
}

macro_rules! clock_cases {
    ($($module:ident ($engine:ident, $reason:literal): $($case:ident),*;)*) => {$(
        mod $module {
            use super::container::Engine;
            $(
                #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
                #[ignore = $reason]
                async fn $case() {
                    super::$case(Engine::$engine).await;
                }
            )*
        }
    )*};
}

clock_cases! {
    postgres (Postgres, "requires KXED_TEST_PG_FAKETIME_IMAGE"):
        a_forward_jump_past_the_lease_hands_over_exactly_once,
        a_backward_jump_neither_takes_over_early_nor_repeats_cron,
        a_forward_jump_past_the_result_ttl_reads_gone_then_not_found,
        a_forward_jump_over_missed_periods_fires_each_misfire_policy_by_contract,
        a_delayed_task_claimed_under_a_leading_storage_clock_runs_no_earlier_than_its_delay;
    mysql (Mysql, "requires KXED_TEST_MYSQL_FAKETIME_IMAGE"):
        a_forward_jump_past_the_lease_hands_over_exactly_once,
        a_backward_jump_neither_takes_over_early_nor_repeats_cron,
        a_forward_jump_past_the_result_ttl_reads_gone_then_not_found,
        a_forward_jump_over_missed_periods_fires_each_misfire_policy_by_contract,
        a_delayed_task_claimed_under_a_leading_storage_clock_runs_no_earlier_than_its_delay;
    tidb (Tidb, "requires KXED_TEST_TIDB_FAKETIME_IMAGE"):
        a_forward_jump_past_the_lease_hands_over_exactly_once,
        a_backward_jump_neither_takes_over_early_nor_repeats_cron,
        a_forward_jump_past_the_result_ttl_reads_gone_then_not_found,
        a_forward_jump_over_missed_periods_fires_each_misfire_policy_by_contract,
        a_delayed_task_claimed_under_a_leading_storage_clock_runs_no_earlier_than_its_delay;
}
