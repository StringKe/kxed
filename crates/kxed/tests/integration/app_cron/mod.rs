use kxed::app::Running;
use kxed::prelude::*;
use kxed::task::TaskSpec;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

mod generation;

static BEATS: AtomicU64 = AtomicU64::new(0);

#[derive(Serialize, Deserialize)]
struct Beat;

#[task(max_input = 64, max_result = 64)]
impl NormalTask for Beat {
    async fn run(self, _: &TaskCtx) -> Result<(), String> {
        BEATS.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct Oversized {
    bytes: Vec<u8>,
}

#[task(max_input = 64, max_result = 64)]
impl NormalTask for Oversized {
    async fn run(self, _: &TaskCtx) -> Result<(), String> {
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct Digest;

#[task(max_input = 64, max_result = 64)]
impl NormalTask for Digest {
    async fn run(self, _: &TaskCtx) -> Result<(), String> {
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct LongIdentity;

/// name 取到上限附近：`App::cron` 以它为计划名，计划名上限必须与 name 一致。
#[task(
    max_input = 64,
    max_result = 64,
    name = "test.app-cron.long-identity.0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
)]
impl NormalTask for LongIdentity {
    async fn run(self, _: &TaskCtx) -> Result<(), String> {
        Ok(())
    }
}

const EVERY_SECOND: &str = "* * * * * * *";
const HOURLY: &str = "0 0 * * * * *";

fn every_second() -> CronSchedule {
    CronSchedule::parse(EVERY_SECOND).unwrap()
}

fn hourly() -> CronSchedule {
    CronSchedule::parse(HOURLY).unwrap()
}

fn shared_storage(directory: &tempfile::TempDir) -> ConfigLoader {
    generation::storage(directory, 0)
}

async fn names(running: &Running) -> Vec<Option<String>> {
    let mut names: Vec<_> = running
        .app()
        .cron_schedules::<Digest>(None, 256)
        .await
        .unwrap()
        .into_iter()
        .map(|schedule| schedule.name)
        .collect();
    names.sort();
    names
}

#[tokio::test]
async fn a_registered_cron_is_scheduled_before_start_returns() {
    let running = App::new()
        .config(crate::ephemeral::config())
        .cron(EVERY_SECOND, Beat)
        .start()
        .await
        .unwrap();
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    while BEATS.load(Ordering::Relaxed) == 0 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "registered Cron never ran"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    running.shutdown().await.unwrap();
}

/// 排程失败让启动回滚：`start` 返回错误，进程级 App 槽位被释放，下一个 App 可以启动。
#[tokio::test]
async fn a_failed_cron_schedule_rolls_back_startup() {
    let error = App::new()
        .config(crate::ephemeral::config())
        .cron(
            every_second(),
            Oversized {
                bytes: vec![0; 256],
            },
        )
        .start()
        .await
        .err()
        .expect("oversized Cron payload must fail startup");
    assert!(error.to_string().contains("Cron schedule for"), "{error}");
    let running = App::new()
        .config(crate::ephemeral::config())
        .start()
        .await
        .unwrap();
    running.shutdown().await.unwrap();
}

/// 同名计划会互相替换，同一 Task 类型下重名在启动前就失败，不让后一个静默覆盖前一个。
#[tokio::test]
async fn a_cron_name_declared_twice_for_one_task_fails_startup() {
    let error = App::new()
        .config(crate::ephemeral::config())
        .cron_named("nightly", EVERY_SECOND, Beat)
        .cron_named("nightly", EVERY_SECOND, Beat)
        .start()
        .await
        .err()
        .expect("a repeated Cron name must fail startup");
    assert!(
        error.to_string().contains("Cron schedule name nightly"),
        "{error}"
    );
}

fn malformed_expression() -> App {
    App::new()
        .config(crate::ephemeral::config())
        .cron("every five seconds", Beat)
}

/// 登记时就能判定的 Cron 错误进预检：预检与 `start` 报出同一条，`start` 不必等全部 plugin ready 才失败。
#[tokio::test]
async fn a_static_cron_error_fails_the_config_check_and_start_alike() {
    let report = malformed_expression().check_config();
    assert!(!report.is_ok(), "{report}");
    let error = malformed_expression()
        .start()
        .await
        .err()
        .expect("a malformed Cron expression must fail startup")
        .to_string();
    assert!(error.contains("Cron schedule for"), "{error}");
    assert!(report.errors.contains(&error), "{report}");

    let report = App::new()
        .config(crate::ephemeral::config())
        .cron_named("", EVERY_SECOND, Beat)
        .check_config();
    assert!(
        report
            .errors
            .iter()
            .any(|error| error.contains("Cron schedule name must be")),
        "{report}"
    );
}

#[tokio::test]
async fn a_name_longer_than_128_bytes_names_its_schedule() {
    assert!(LongIdentity::NAME.len() > 128);
    let running = App::new()
        .config(crate::ephemeral::config())
        .cron(HOURLY, LongIdentity)
        .start()
        .await
        .unwrap();
    let listed = running
        .app()
        .cron_schedules::<LongIdentity>(None, 256)
        .await
        .unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].name.as_deref(), Some(LongIdentity::NAME));
    running.shutdown().await.unwrap();
}

/// 删掉 `App::cron` 后下次启动取消它建的计划；运行期 `declare_cron` 与 `schedule_cron` 建的计划不受影响。
#[kxed::tokio::test(flavor = "multi_thread")]
async fn a_removed_app_cron_is_cancelled_on_the_next_start() {
    let directory = tempfile::tempdir().unwrap();
    let running = App::new()
        .config(shared_storage(&directory))
        .cron(HOURLY, Digest)
        .cron_named("weekly", HOURLY, Digest)
        .start()
        .await
        .unwrap();
    let ctx = running.app().clone();
    ctx.declare_cron("runtime", HOURLY, Digest).await.unwrap();
    let content = ctx.schedule_cron(EVERY_SECOND, Digest).await.unwrap();
    let identity = Some(Digest::NAME.to_owned());
    let mut declared = vec![
        None,
        Some("runtime".to_owned()),
        identity.clone(),
        Some("weekly".to_owned()),
    ];
    declared.sort();
    assert_eq!(names(&running).await, declared);
    running.shutdown().await.unwrap();

    let running = App::new()
        .config(shared_storage(&directory))
        .cron(HOURLY, Digest)
        .start()
        .await
        .unwrap();
    let mut kept = vec![None, Some("runtime".to_owned()), identity];
    kept.sort();
    assert_eq!(names(&running).await, kept);
    assert!(
        running
            .app()
            .lookup_cron::<Digest>(&content.id().to_string())
            .await
            .is_ok()
    );
    let malformed = running
        .app()
        .lookup_cron::<Digest>("not-a-schedule-id")
        .await
        .unwrap_err();
    assert!(matches!(
        malformed,
        kxed::task::CronLookupError::InvalidId(_)
    ));
    assert_eq!(AppErr::from(malformed).status().as_u16(), 400);
    running.shutdown().await.unwrap();

    let running = App::new()
        .config(shared_storage(&directory))
        .start()
        .await
        .unwrap();
    assert_eq!(
        names(&running).await,
        vec![None, Some("runtime".to_owned())],
        "removing the last App::cron cancels its schedule as well"
    );
    running.shutdown().await.unwrap();
}
