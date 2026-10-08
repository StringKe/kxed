use kxed::prelude::*;
use kxed::RuntimeConfig;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

static BEATS: AtomicU64 = AtomicU64::new(0);

#[task(mode = "normal", output = (), error = String, max_input = 64, max_result = 64)]
struct Beat;

impl NormalTask for Beat {
    async fn run(self, _: &TaskCtx) -> Result<(), String> {
        BEATS.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
}

#[task(mode = "normal", output = (), error = String, max_input = 64, max_result = 64)]
struct Oversized {
    bytes: Vec<u8>,
}

impl NormalTask for Oversized {
    async fn run(self, _: &TaskCtx) -> Result<(), String> {
        Ok(())
    }
}

fn every_second() -> CronSchedule {
    CronSchedule::parse("* * * * * * *").unwrap()
}

#[tokio::test]
async fn a_registered_cron_is_scheduled_before_start_returns() {
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().unwrap())
        .cron(Beat, every_second(), TaskOptions::default())
        .start()
        .await
        .unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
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
        .runtime_config(RuntimeConfig::ephemeral().unwrap())
        .cron(
            Oversized {
                bytes: vec![0; 256],
            },
            every_second(),
            TaskOptions::default(),
        )
        .start()
        .await
        .err()
        .expect("oversized Cron payload must fail startup");
    assert!(error.to_string().contains("Cron schedule for"), "{error}");
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().unwrap())
        .start()
        .await
        .unwrap();
    running.shutdown().await.unwrap();
}

/// 同名计划会互相替换，同一 Task 类型下重名在启动前就失败，不让后一个静默覆盖前一个。
#[tokio::test]
async fn a_cron_name_declared_twice_for_one_task_fails_startup() {
    let error = App::new()
        .runtime_config(RuntimeConfig::ephemeral().unwrap())
        .cron_named("nightly", Beat, every_second(), TaskOptions::default())
        .cron_named("nightly", Beat, every_second(), TaskOptions::default())
        .start()
        .await
        .err()
        .expect("a repeated Cron name must fail startup");
    assert!(
        error.to_string().contains("Cron schedule name nightly"),
        "{error}"
    );
}
