use crate::prelude::*;
use crate::task::TaskSpec;
use crate::testing::tasks::DRAIN_POLL;
use crate::testing::{config, geometric_midpoint, DrainReport, TestApp, EVENT_LIMIT};
use std::time::Duration;

#[derive(Serialize, Deserialize)]
struct Settle;

#[task]
impl NormalTask for Settle {
    async fn run(self, _: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

const HOURLY: &str = "0 0 * * * *";
fn hours(count: u64) -> Duration {
    Duration::from_secs(count * 3_600)
}

async fn start(misfire: CronMisfire, grace: &str) -> TestApp {
    let loader = config()
        .with_override("tasks.cron.misfire_grace", grace)
        .unwrap();
    let schedule = CronSchedule::parse(HOURLY).unwrap().with_misfire(misfire);
    let app = App::new().config(loader).cron(schedule, Settle);
    TestApp::start(app).await.unwrap()
}

async fn settled_after(app: &TestApp, by: Duration) -> DrainReport {
    app.clock().travel(by);
    app.sync_cron_clock().await;
    app.drain_tasks().await
}

/// `CatchUp` 把前移期间的每个整点都补成一次 occurrence。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn catch_up_runs_every_missed_occurrence_after_travelling() {
    let app = start(CronMisfire::CatchUp, "1m").await;
    let report = settled_after(&app, hours(3)).await;
    app.shutdown().await.unwrap();
    assert_eq!(report.succeeded, 3);
}

/// 缺省的 `Latest` 把一天的积压合并成最后一次。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn latest_merges_a_day_of_backlog_into_one_occurrence() {
    let app = start(CronMisfire::Latest, "1m").await;
    let report = settled_after(&app, hours(24)).await;
    app.shutdown().await.unwrap();
    assert_eq!(report.succeeded, 1);
}

/// `Skip` 在最后一个到期 occurrence 落后超过宽限时整批跳过，宽限足够大时照常触发它。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn skip_fires_the_last_occurrence_only_within_the_grace() {
    let strict = start(CronMisfire::Skip, "1ms").await;
    let skipped = settled_after(&strict, hours(24)).await;
    strict.shutdown().await.unwrap();
    let lenient = start(CronMisfire::Skip, "2h").await;
    let fired = settled_after(&lenient, hours(24)).await;
    lenient.shutdown().await.unwrap();
    assert_eq!((skipped.succeeded, fired.succeeded), (0, 1));
}

/// 没有调用 `sync_cron_clock` 时前移不影响 Cron，调用之后补出的 occurrence 只来自前移的那一段。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_clock_alone_does_not_move_the_schedules() {
    let app = start(CronMisfire::CatchUp, "1m").await;
    app.clock().travel(hours(2));
    let before = app.drain_tasks().await;
    app.sync_cron_clock().await;
    let after = app.drain_tasks().await;
    app.clock().travel_back();
    app.sync_cron_clock().await;
    let back = app.drain_tasks().await;
    app.shutdown().await.unwrap();
    assert_eq!(
        (before.succeeded, after.succeeded, back.succeeded),
        (0, 2, 0)
    );
}

/// 补出的 occurrence 一写进存储就已到期：关掉执行面让它停在 `scheduled`，证明积压把它算作可执行的记录。
/// `drain_tasks` 只看排队与执行中时会在后台领取之前就返回，整仓并行负载下 `Skip` 的宽限一半因此偶发读到 0 次。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_due_occurrence_is_executable_backlog_before_the_dispatcher_claims_it() {
    let loader = config()
        .with_override("tasks.cron.misfire_grace", "2h")
        .unwrap()
        .with_override("tasks.execution.enabled", false)
        .unwrap();
    let schedule = CronSchedule::parse(HOURLY)
        .unwrap()
        .with_misfire(CronMisfire::Skip);
    let app = TestApp::start(App::new().config(loader).cron(schedule, Settle))
        .await
        .unwrap();
    app.clock().travel(hours(24));
    app.sync_cron_clock().await;
    let backlog = app.task_service().backlog().await.unwrap();
    app.shutdown().await.unwrap();
    let row = backlog
        .iter()
        .find(|row| row.name == Settle::NAME)
        .expect("the declared schedule has a backlog row");
    assert_eq!((row.scheduled, row.due), (1, 1), "{backlog:?}");
    assert!(row.has_active_work(), "{backlog:?}");
}

/// 执行面关掉时补出的 occurrence 不会被领取：`drain_tasks` 必须一直等它，不能在两轮轮询后当成空积压返回。
/// 观察窗口取两个轮询周期与 `EVENT_LIMIT` 的几何中点。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn drain_keeps_waiting_while_a_due_occurrence_is_unclaimed() {
    let loader = config()
        .with_override("tasks.cron.misfire_grace", "2h")
        .unwrap()
        .with_override("tasks.execution.enabled", false)
        .unwrap();
    let schedule = CronSchedule::parse(HOURLY)
        .unwrap()
        .with_misfire(CronMisfire::Skip);
    let app = TestApp::start(App::new().config(loader).cron(schedule, Settle))
        .await
        .unwrap();
    app.clock().travel(hours(24));
    app.sync_cron_clock().await;
    let window = geometric_midpoint(DRAIN_POLL * 2, EVENT_LIMIT);
    let returned = tokio::time::timeout(window, app.drain_tasks()).await;
    app.shutdown().await.unwrap();
    assert!(
        returned.is_err(),
        "drain_tasks returned with a due occurrence unclaimed: {returned:?}"
    );
}
