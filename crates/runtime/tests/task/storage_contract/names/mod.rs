use crate::service_support::{settings, until_async};
use kxed_core::plugin::AppState;
use kxed_core::testing::PluginHarness;
use kxed_runtime::task::storage::TaskStore;
use kxed_runtime::task::{
    key_of, NormalTask, TaskCtx, TaskId, TaskMode, TaskPlugin, TaskService, TaskSpec, TaskStatus,
};
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

mod unclaimed;
use unclaimed::Unclaimed;

const SOURCE_NAME: &str = "name_test.Before";

/// 写入既有记录的源声明。
#[derive(Clone, Serialize, Deserialize)]
pub struct Before(pub u64);

impl TaskSpec for Before {
    type Output = u64;
    type Error = String;
    const KEY: u64 = key_of(SOURCE_NAME);
    const NAME: &'static str = SOURCE_NAME;
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for Before {
    async fn run(self, _: &TaskCtx) -> Result<u64, String> {
        Err("source declaration must not run when claimed via alias".to_owned())
    }
}

/// 通过 `ALIASES` 声明接管 `name_test.Before` 记录的目标声明。
#[derive(Clone, Serialize, Deserialize)]
pub struct Renamed(pub u64);

static RENAMED_RUNS: Mutex<Vec<u64>> = Mutex::new(Vec::new());

impl TaskSpec for Renamed {
    type Output = u64;
    type Error = String;
    const KEY: u64 = key_of("name_test.Renamed");
    const NAME: &'static str = "name_test.Renamed";
    const ALIASES: &'static [&'static str] = &[SOURCE_NAME];
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for Renamed {
    async fn run(self, _: &TaskCtx) -> Result<u64, String> {
        RENAMED_RUNS.lock().unwrap().push(self.0);
        Ok(self.0)
    }
}

/// 源声明进程仅接纳记录而不领取，退出后将未结束记录留在存储中供后续进程处理。
async fn seed_unclaimed_records(store: &Arc<dyn TaskStore>, seeds: &[u64]) -> Vec<TaskId> {
    let unclaimed: Arc<dyn TaskStore> = Arc::new(Unclaimed(store.clone(), Duration::ZERO));
    let before = TaskService::with_storage(settings(), AppState::default(), unclaimed)
        .await
        .unwrap();
    before.register_normal::<Before>().unwrap();
    let mut ids = Vec::new();
    for seed in seeds {
        let handle = before.submit(Before(*seed)).max_result(128).await.unwrap();
        ids.push(handle.id());
    }
    before.shutdown().await.unwrap();
    ids
}

/// 目标声明通过 `aliases` 绑定源声明名称后，可领取并执行该名称下的既有记录。
pub async fn an_old_name_is_claimed_through_an_alias(store: Arc<dyn TaskStore>) {
    let seed = u64::from_le_bytes(*uuid::Uuid::new_v4().as_bytes().first_chunk().unwrap());
    let ids = seed_unclaimed_records(&store, &[seed]).await;
    let after = TaskService::with_storage(settings(), AppState::default(), store.clone())
        .await
        .unwrap();
    after.register_normal::<Renamed>().unwrap();
    until_async(async || {
        store
            .get(ids[0])
            .await
            .unwrap()
            .is_some_and(|task| task.status == TaskStatus::Succeeded)
    })
    .await;
    assert!(RENAMED_RUNS.lock().unwrap().contains(&seed));
    after.shutdown().await.unwrap();
}

/// 没有任何声明或别名认领的记录不拒绝启动：每组写一条 warn，gauge 等于未结束的条数。
pub async fn unregistered_records_warn_and_set_the_gauge(store: Arc<dyn TaskStore>) {
    seed_unclaimed_records(&store, &[1, 2, 3]).await;
    let warnings = Warnings::default();
    let _guard = tracing::subscriber::set_default(warnings.clone());
    let mut harness = PluginHarness::new()
        .plugin(TaskPlugin::new(settings()).with_storage(store))
        .boot()
        .await
        .unwrap();
    let service = harness.require_state::<TaskService>().unwrap();
    let metrics = service.render_metrics();
    assert!(
        metrics.contains("kxed_task_unregistered_name_records 3\n"),
        "{metrics}"
    );
    let warned = warnings.0.lock().unwrap().clone();
    assert!(
        warned.iter().any(|line| line.contains(SOURCE_NAME)
            && line.contains("pending=3")
            && line.contains("add #[task(aliases = [..])] or redeploy the old declaration")),
        "{warned:?}"
    );
    let backlog = service.backlog().await.unwrap();
    assert!(
        backlog
            .iter()
            .any(|entry| entry.name == SOURCE_NAME && entry.unfinished == 3),
        "{backlog:?}"
    );
    harness.shutdown().await.unwrap();
}

/// 超过 Redis 一页（512 条）的积压在扫描慢于 `control_timeout` 时仍能读完：普查不受为续租设的单次控制期限约束。
pub async fn a_backlog_beyond_one_page_outlasts_the_control_timeout(store: Arc<dyn TaskStore>) {
    let seeds: Vec<u64> = (0..600).collect();
    seed_unclaimed_records(&store, &seeds).await;
    let settings = settings();
    let slow: Arc<dyn TaskStore> = Arc::new(Unclaimed(store, settings.control_timeout() * 2));
    let service = TaskService::with_storage(settings, AppState::default(), slow)
        .await
        .unwrap();
    let backlog = service.backlog().await.unwrap();
    let target = backlog
        .iter()
        .find(|entry| entry.name == SOURCE_NAME)
        .unwrap_or_else(|| panic!("{backlog:?}"));
    assert_eq!(
        (target.unfinished, target.scheduled + target.queued),
        (600, 600),
        "{target:?}"
    );
    service.shutdown().await.unwrap();
}

/// 只收本 crate 的 warn；`set_default` 装在 current-thread runtime 上，plugin start 在同一线程。
#[derive(Clone, Default)]
struct Warnings(Arc<Mutex<Vec<String>>>);

struct Fields<'a>(&'a mut String);

impl Visit for Fields<'_> {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        let _ = write!(self.0, "{}={value:?} ", field.name());
    }
}

impl Subscriber for Warnings {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.target().starts_with("kxed_runtime::task")
    }
    fn event(&self, event: &Event<'_>) {
        if *event.metadata().level() == Level::WARN {
            let mut line = String::new();
            event.record(&mut Fields(&mut line));
            self.0.lock().unwrap().push(line);
        }
    }
    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }
    fn record(&self, _: &Id, _: &Record<'_>) {}
    fn record_follows_from(&self, _: &Id, _: &Id) {}
    fn enter(&self, _: &Id) {}
    fn exit(&self, _: &Id) {}
}
