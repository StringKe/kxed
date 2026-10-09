use kxed::prelude::*;
use kxed::{RuntimeConfig, TaskSpec};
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

#[task(mode = "normal", output = (), error = String, max_input = 64, max_result = 64)]
struct Digest;

impl NormalTask for Digest {
    async fn run(self, _: &TaskCtx) -> Result<(), String> {
        Ok(())
    }
}

/// identity 取到上限附近：`App::cron` 以它为计划名，计划名上限必须与 identity 一致。
#[task(
    mode = "normal",
    output = (),
    error = String,
    max_input = 64,
    max_result = 64,
    identity = "test.app-cron.long-identity.0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
)]
struct LongIdentity;

impl NormalTask for LongIdentity {
    async fn run(self, _: &TaskCtx) -> Result<(), String> {
        Ok(())
    }
}

fn every_second() -> CronSchedule {
    CronSchedule::parse("* * * * * * *").unwrap()
}

fn hourly() -> CronSchedule {
    CronSchedule::parse("0 0 * * * * *").unwrap()
}

fn shared_storage(directory: &tempfile::TempDir) -> RuntimeConfig {
    let tasks = directory.path().join("tasks.sqlite");
    let mut loader = ConfigLoader::testing()
        .with_override(
            "tasks.storage.url",
            format!("sqlite://{}?mode=rwc", tasks.display()),
        )
        .unwrap();
    for key in [
        "fabric.cluster.bind",
        "fabric.gossip.bind",
        "server.http.bind",
        "server.tcp.bind",
        "server.udp.bind",
    ] {
        loader = loader.with_override(key, "127.0.0.1:0").unwrap();
    }
    RuntimeConfig::from_repository(loader.load().unwrap()).unwrap()
}

async fn names(running: &kxed::Running) -> Vec<Option<String>> {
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
        .runtime_config(RuntimeConfig::ephemeral().unwrap())
        .cron(Beat, every_second(), TaskOptions::default())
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

fn mismatched_priority() -> App {
    App::new()
        .runtime_config(RuntimeConfig::ephemeral().unwrap())
        .cron(
            Beat,
            every_second(),
            TaskOptions::default().with_priority(kxed::TaskPriority::High),
        )
}

/// 登记时就能判定的 Cron 错误进预检：预检与 `start` 报出同一条，`start` 不必等全部 plugin ready 才失败。
#[tokio::test]
async fn a_static_cron_error_fails_the_config_check_and_start_alike() {
    let report = mismatched_priority().check_config();
    assert!(!report.is_ok(), "{report}");
    let error = mismatched_priority()
        .start()
        .await
        .err()
        .expect("a Cron priority other than the declaration must fail startup")
        .to_string();
    assert!(error.contains("Cron schedule for"), "{error}");
    assert!(report.errors.contains(&error), "{report}");

    let report = App::new()
        .runtime_config(RuntimeConfig::ephemeral().unwrap())
        .cron_named("", Beat, every_second(), TaskOptions::default())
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
async fn an_identity_longer_than_128_bytes_names_its_schedule() {
    assert!(LongIdentity::IDENTITY.len() > 128);
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().unwrap())
        .cron(LongIdentity, hourly(), TaskOptions::default())
        .start()
        .await
        .unwrap();
    let listed = running
        .app()
        .cron_schedules::<LongIdentity>(None, 256)
        .await
        .unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].name.as_deref(), Some(LongIdentity::IDENTITY));
    running.shutdown().await.unwrap();
}

/// 删掉 `App::cron` 后下次启动取消它建的计划；运行期 `declare_cron` 与 `schedule_cron` 建的计划不受影响。
#[kxed::tokio::test(flavor = "multi_thread")]
async fn a_removed_app_cron_is_cancelled_on_the_next_start() {
    let directory = tempfile::tempdir().unwrap();
    let running = App::new()
        .runtime_config(shared_storage(&directory))
        .cron(Digest, hourly(), TaskOptions::default())
        .cron_named("weekly", Digest, hourly(), TaskOptions::default())
        .start()
        .await
        .unwrap();
    let ctx = running.app().clone();
    ctx.declare_cron("runtime", Digest, hourly(), TaskOptions::default())
        .await
        .unwrap();
    let content = ctx
        .schedule_cron(Digest, every_second(), TaskOptions::default())
        .await
        .unwrap();
    let identity = Some(Digest::IDENTITY.to_owned());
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
        .runtime_config(shared_storage(&directory))
        .cron(Digest, hourly(), TaskOptions::default())
        .start()
        .await
        .unwrap();
    let mut kept = vec![None, Some("runtime".to_owned()), identity];
    kept.sort();
    assert_eq!(names(&running).await, kept);
    assert!(running
        .app()
        .lookup_schedule::<Digest>(content.id())
        .await
        .is_ok());
    running.shutdown().await.unwrap();

    let running = App::new()
        .runtime_config(shared_storage(&directory))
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

async fn start_generation(
    directory: &tempfile::TempDir,
    generation: u64,
    weekly: bool,
) -> kxed::Running {
    let mut app = App::new()
        .runtime_config(shared_storage(directory))
        .cron_generation(generation)
        .cron(Digest, hourly(), TaskOptions::default());
    if weekly {
        app = app.cron_named("weekly", Digest, hourly(), TaskOptions::default());
    }
    app.start().await.unwrap()
}

/// 滚动发布中旧代次的进程重启不撤掉新版本加的 `App::cron`；更高代次不再声明时才取消。
#[kxed::tokio::test(flavor = "multi_thread")]
async fn an_older_cron_generation_keeps_plans_added_by_a_newer_one() {
    let directory = tempfile::tempdir().unwrap();
    let identity = Some(Digest::IDENTITY.to_owned());
    let mut both = vec![identity.clone(), Some("weekly".to_owned())];
    both.sort();

    let v1 = start_generation(&directory, 1, false).await;
    v1.shutdown().await.unwrap();
    let v2 = start_generation(&directory, 2, true).await;
    assert_eq!(names(&v2).await, both);
    v2.shutdown().await.unwrap();

    let restarted = start_generation(&directory, 1, false).await;
    assert_eq!(
        names(&restarted).await,
        both,
        "generation 1 must not retire a plan declared by generation 2"
    );
    restarted.shutdown().await.unwrap();

    let v3 = start_generation(&directory, 3, false).await;
    assert_eq!(names(&v3).await, vec![identity]);
    v3.shutdown().await.unwrap();
}

#[tokio::test]
async fn cron_generation_set_twice_fails_startup() {
    let error = App::new()
        .runtime_config(RuntimeConfig::ephemeral().unwrap())
        .cron_generation(1)
        .cron_generation(2)
        .start()
        .await
        .err()
        .expect("a second cron_generation must fail startup");
    assert!(
        error.to_string().contains("App::cron_generation"),
        "{error}"
    );
}
