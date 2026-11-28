use crate::prelude::*;
use crate::task::{TaskOutcome, TaskPriority, TaskStatus, Unique, UniqueConflict, UniquePolicy};
use crate::testing::{config, TestApp, EVENT_LIMIT};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::time::{Duration, SystemTime};

#[derive(Serialize, Deserialize, Debug, PartialEq)]
struct Parcel {
    order: u64,
}

#[task]
impl NormalTask for Parcel {
    async fn run(self, _: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct Heartbeat;

#[task]
impl NormalTask for Heartbeat {
    async fn run(self, _: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

/// 两小时后才执行：断言期间执行面领不到它，提交记录不受执行影响。
const LATER: Duration = Duration::from_secs(2 * 3600);

async fn ship(ctx: AppCtx, Path(order): Path<u64>) -> Result<StatusCode, AppErr> {
    ctx.submit(Parcel { order })
        .priority(TaskPriority::High)
        .after(LATER)
        .key(format!("ship-{order}"))
        .unique_until_started(format!("parcel-{order}"))
        .await?;
    ctx.submit(Parcel { order: order + 100 }).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn started() -> TestApp {
    let loader = config()
        .with_override("tasks.execution.enabled", false)
        .unwrap();
    let app = App::new().routes(|router| {
        router.post("/ship/{order}", ship);
    });
    TestApp::start(app.config(loader)).await.unwrap()
}

fn panic_message(assertion: impl FnOnce()) -> String {
    let payload = catch_unwind(AssertUnwindSafe(assertion)).expect_err("the assertion should fail");
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| {
            payload
                .downcast_ref::<&str>()
                .map(|text| (*text).to_owned())
        })
        .unwrap_or_default()
}

/// 优先级、`.after` 定下的执行时刻、幂等键与唯一键按提交如实记录；没写的选项取声明值或为空。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn submissions_record_the_submit_options() {
    let app = started().await;
    let before = SystemTime::now();
    app.post_json("/ship/1", &()).await.assert_status(204);
    let submissions = app.submissions::<Parcel>();
    app.shutdown().await.unwrap();
    let [delayed, plain] = submissions.as_slice() else {
        panic!("expected two submissions, found {submissions:?}");
    };
    assert_eq!(delayed.input, Parcel { order: 1 });
    assert_eq!(delayed.priority, TaskPriority::High);
    assert_eq!(delayed.key.as_deref(), Some("ship-1"));
    let run_at = delayed.run_at.expect("`.after` sets the run time");
    assert!(run_at >= before + LATER, "{run_at:?}");
    let unique = Unique::new("parcel-1", UniquePolicy::UntilStarted).unwrap();
    assert_eq!(delayed.unique, Some(unique));
    assert_eq!(plain.input, Parcel { order: 101 });
    assert_eq!(plain.priority, TaskPriority::default());
    assert_eq!(
        (plain.run_at, plain.key.as_deref(), plain.deadline),
        (None, None, None)
    );
    assert!(plain.exclusive.is_none() && plain.unique.is_none());
}

/// 提交处的唯一设置按调用顺序覆盖：`.unique_until_started(k)` 顶掉前一个键与阶段；`.unique_period(600s)` 与 `.unique_on_conflict(Replace)` 的组合照常提交，记录里的 `Unique` 带窗口与 `Replace`，同键的后一条取消还没开始执行的前一条。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn submit_site_unique_terms_apply_in_write_order() {
    let app = started().await;
    let context = app.app();
    let started_by = context
        .submit(Parcel { order: 3 })
        .unique("order:1")
        .unique_until_started("order:2")
        .await
        .unwrap();
    let window = Duration::from_secs(600);
    let replaced = context
        .submit(Parcel { order: 4 })
        .unique("order:3")
        .unique_period(window)
        .unique_on_conflict(UniqueConflict::Replace)
        .await
        .unwrap();
    let replacing = context
        .submit(Parcel { order: 5 })
        .unique("order:3")
        .unique_period(window)
        .unique_on_conflict(UniqueConflict::Replace)
        .await
        .unwrap();
    assert_ne!(replacing.id(), replaced.id());
    assert_eq!(started_by.status().await.unwrap(), TaskStatus::Queued);
    assert_eq!(replaced.status().await.unwrap(), TaskStatus::Cancelled);
    assert_eq!(replacing.status().await.unwrap(), TaskStatus::Queued);
    let submissions = app.submissions::<Parcel>();
    app.shutdown().await.unwrap();
    let recorded: Vec<_> = submissions
        .into_iter()
        .map(|submission| submission.unique)
        .collect();
    let started = Unique::new("order:2", UniquePolicy::UntilStarted).unwrap();
    let windowed = Unique::new("order:3", UniquePolicy::UntilFinished)
        .unwrap()
        .with_period(Some(window))
        .unwrap()
        .with_conflict(UniqueConflict::Replace);
    assert_eq!(
        recorded,
        [Some(started), Some(windowed.clone()), Some(windowed)]
    );
}

/// 断言通过时不 panic；失败时消息列出实际记录的输入与选项。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn submission_assertions_list_what_was_recorded_when_they_fail() {
    let app = started().await;
    app.assert_nothing_submitted();
    app.post_json("/ship/2", &()).await.assert_status(204);
    app.assert_submitted::<Parcel>(|submission| submission.key.as_deref() == Some("ship-2"));
    app.assert_submitted_times::<Parcel>(2);
    app.assert_submitted_times::<Heartbeat>(0);
    let unmatched =
        panic_message(|| app.assert_submitted::<Parcel>(|submission| submission.input.order == 9));
    let counted = panic_message(|| app.assert_submitted_times::<Parcel>(1));
    let nothing = panic_message(|| app.assert_nothing_submitted());
    app.shutdown().await.unwrap();
    for message in [&unmatched, &counted, &nothing] {
        assert!(message.contains(r#"{"order":2}"#), "{message}");
        assert!(message.contains(r#"{"order":102}"#), "{message}");
        assert!(message.contains(r#"key=Some("ship-2")"#), "{message}");
        assert!(
            message.contains(
                r#"unique=Some(Unique { key: "parcel-2", policy: UntilStarted, period: None, conflict: Keep })"#
            ),
            "{message}"
        );
    }
    assert!(counted.contains("expected 1"), "{counted}");
}

/// `app.tasks()` 与 handler 里的 `ctx.tasks()` 是同一个方法：立即触发一个计划，按返回的 id 等到它执行完。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tasks_triggers_a_cron_schedule_and_its_outcome_settles() {
    let app = TestApp::start(App::new()).await.unwrap();
    let schedule = app
        .app()
        .schedule_cron("0 0 0 1 1 * 2099", Heartbeat)
        .await
        .unwrap();
    let tasks = app.tasks().unwrap();
    let id = tasks.trigger_cron(schedule.id()).await.unwrap();
    let handle = app.app().lookup_task::<Heartbeat>(id).await.unwrap();
    let outcome = tokio::time::timeout(EVENT_LIMIT, handle.outcome()).await;
    app.shutdown().await.unwrap();
    let outcome = outcome.expect("the triggered task settles").unwrap();
    assert!(
        matches!(outcome.as_ref(), TaskOutcome::Succeeded(())),
        "{outcome:?}"
    );
}
