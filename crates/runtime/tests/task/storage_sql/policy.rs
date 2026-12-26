use super::service_support::{STORAGE_SETTLE, settings, until_async};
use super::support::DatabaseFixture;
use kxed_core::AppCtxAccess as _;
use kxed_core::plugin::PluginManager;
use kxed_runtime::task::{
    CronSchedule, CronScheduleError, ExclusivePolicy, NormalTask, TaskCtx, TaskHandle, TaskMode,
    TaskOptionsError, TaskOutcome, TaskRegisterError, TaskService, TaskSettings, TaskSpec,
};
use sea_orm::{ConnectionTrait, DbBackend, Statement};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Default)]
struct Journal(Mutex<Vec<String>>);

impl Journal {
    fn push(ctx: &TaskCtx, line: String) {
        ctx.app()
            .state::<Self>()
            .expect("journal state")
            .0
            .lock()
            .unwrap()
            .push(line);
    }

    fn hits(&self, target: &str) -> usize {
        self.0
            .lock()
            .unwrap()
            .iter()
            .filter(|line| line.as_str() == target)
            .count()
    }
}

#[derive(Serialize, Deserialize)]
struct ParentStep {
    fail: bool,
}

impl TaskSpec for ParentStep {
    type Output = ();
    type Error = String;
    const KEY: u64 = 7_340_818;
    const NAME: &'static str = "tests.storage_sql.policy_parent";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 256;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for ParentStep {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), String> {
        if self.fail {
            Err("parent failed".to_owned())
        } else {
            Ok(())
        }
    }
}

#[derive(Serialize, Deserialize)]
struct PolicyTask;

impl TaskSpec for PolicyTask {
    type Output = ();
    type Error = String;
    const KEY: u64 = 7_340_819;
    const NAME: &'static str = "tests.storage_sql.policy_task";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 256;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
    const UNIQUE: bool = true;
    const EXCLUSIVE: bool = true;
    const EXCLUSIVE_POLICY: ExclusivePolicy = ExclusivePolicy::Skip;

    fn unique_key(&self) -> Option<String> {
        Some(String::from("policy:unique"))
    }

    fn exclusive_key(&self) -> Option<String> {
        Some(String::from("policy:exclusive"))
    }
}

impl NormalTask for PolicyTask {
    async fn run(self, ctx: &TaskCtx) -> Result<(), String> {
        Journal::push(ctx, String::from("policy-ran"));
        Ok(())
    }
}

/// 仅通过实例方法动态提供 `exclusive_key` 的任务，用于校验内存模式下定时计划注册前显式拒绝。
#[derive(Serialize, Deserialize)]
struct DynamicExclusiveTask;

impl TaskSpec for DynamicExclusiveTask {
    type Output = ();
    type Error = String;
    const KEY: u64 = 7_340_820;
    const NAME: &'static str = "tests.storage_sql.dynamic_exclusive";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 256;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
    const EXCLUSIVE_POLICY: ExclusivePolicy = ExclusivePolicy::Skip;

    fn exclusive_key(&self) -> Option<String> {
        Some(String::from("dynamic:exclusive"))
    }
}

impl NormalTask for DynamicExclusiveTask {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), String> {
        Ok(())
    }
}

async fn settled<T: TaskSpec>(handle: &TaskHandle<T>) -> Arc<TaskOutcome<T::Output, T::Error>> {
    tokio::time::timeout(STORAGE_SETTLE, super::service_support::settled(handle))
        .await
        .unwrap()
        .unwrap()
}

/// 回归 F06：直接提交、批量提交、`.then`、`.catch`、`trigger_cron` 与自然到点触发复用同一份声明策略（`UNIQUE` + `EXCLUSIVE_POLICY=Skip`）。
#[tokio::test]
async fn declared_unique_and_exclusive_policy_hold_across_all_submission_paths() {
    // 内存模式无法跨进程重建互斥/唯一策略：声明常量在注册期拒绝，动态键在定时注册前拒绝。
    let memory = TaskService::new(TaskSettings::default()).unwrap();
    assert!(matches!(
        memory.register_normal::<PolicyTask>(),
        Err(TaskRegisterError::UniqueRequiresDurable { .. })
    ));
    memory.register_normal::<DynamicExclusiveTask>().unwrap();
    let rejected = memory
        .schedule_cron(
            CronSchedule::parse("0 0 0 1 1 * 2099").unwrap(),
            DynamicExclusiveTask,
        )
        .await;
    assert!(matches!(
        rejected,
        Err(CronScheduleError::InvalidOptions(
            TaskOptionsError::ExclusiveNeedsStorage
        ))
    ));
    memory.shutdown().await.unwrap();

    let fixture = DatabaseFixture::new().await;
    assert_eq!(fixture.database.get_database_backend(), DbBackend::Sqlite);
    let mut manager = PluginManager::new();
    let journal = manager.provide(Journal::default()).unwrap();
    let store = Arc::new(fixture.store.clone());
    let service = TaskService::with_storage(settings(), manager.app_state(), store)
        .await
        .unwrap();
    service.register_normal::<ParentStep>().unwrap();
    service.register_normal::<PolicyTask>().unwrap();

    let read_rows = || async {
        let sql = format!(
            "SELECT exclusive_key, exclusive_mode FROM {} WHERE name='tests.storage_sql.policy_task' ORDER BY rowid",
            fixture.store.tables().records
        );
        fixture
            .database
            .query_all_raw(Statement::from_string(DbBackend::Sqlite, sql))
            .await
            .unwrap()
            .into_iter()
            .map(|row| {
                (
                    row.try_get::<Option<String>>("", "exclusive_key").unwrap(),
                    row.try_get::<i64>("", "exclusive_mode").unwrap(),
                )
            })
            .collect::<Vec<_>>()
    };

    // 1. 先以 1 小时延迟占住唯一键；直接、批量、then、catch 与 trigger_cron 都必须复用原持有者，不得重复执行或落盘。
    let first = service
        .submit(PolicyTask)
        .after(Duration::from_secs(3600))
        .await
        .unwrap();
    let direct = service.submit(PolicyTask).await.unwrap();
    let batch = service.submit_all([PolicyTask]).await.unwrap();
    assert_eq!(direct.id(), first.id());
    assert_eq!(batch[0].id(), first.id());

    let parent_ok = service
        .submit(ParentStep { fail: false })
        .then(PolicyTask)
        .await
        .unwrap();
    let _ = settled(&parent_ok).await;

    let parent_err = service
        .submit(ParentStep { fail: true })
        .catch(PolicyTask)
        .await
        .unwrap();
    let _ = settled(&parent_err).await;

    let schedule = service
        .schedule_cron(CronSchedule::parse("0 0 0 1 1 * 2099").unwrap(), PolicyTask)
        .await
        .unwrap();
    let triggered = service.trigger_cron(schedule.id()).await.unwrap();
    assert_eq!(triggered, first.id());
    assert_eq!(journal.hits("policy-ran"), 0);
    assert_eq!(
        read_rows().await,
        vec![(Some("policy:exclusive".to_owned()), 1)]
    );

    // 2. 取消原持有者释放唯一键后，then / catch / trigger_cron 落盘的新记录均保留 exclusive_key 与 Skip(1)。
    first.cancel().await.unwrap();
    let p1 = service
        .submit(ParentStep { fail: false })
        .then(PolicyTask)
        .await
        .unwrap();
    let _ = settled(&p1).await;
    until_async(async || journal.hits("policy-ran") == 1).await;

    let p2 = service
        .submit(ParentStep { fail: true })
        .catch(PolicyTask)
        .await
        .unwrap();
    let _ = settled(&p2).await;
    until_async(async || journal.hits("policy-ran") == 2).await;

    let manual = service.trigger_cron(schedule.id()).await.unwrap();
    let manual_handle = service.lookup_task::<PolicyTask>(manual).await.unwrap();
    let _ = settled(&manual_handle).await;
    assert_eq!(journal.hits("policy-ran"), 3);

    // 3. 自然到点触发：先在唯一键被占用时确认跳过重复落盘，再取消占位确认自然触发落盘并保留 Skip(1)。
    let blocker = service
        .submit(PolicyTask)
        .after(Duration::from_secs(3600))
        .await
        .unwrap();
    let rows_before_natural = read_rows().await.len();
    let natural = service
        .schedule_cron(CronSchedule::parse("* * * * * * *").unwrap(), PolicyTask)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(1_300)).await;
    assert_eq!(journal.hits("policy-ran"), 3);
    assert_eq!(read_rows().await.len(), rows_before_natural);

    blocker.cancel().await.unwrap();
    until_async(async || journal.hits("policy-ran") >= 4).await;
    natural.cancel().await.unwrap();
    schedule.cancel().await.unwrap();

    let rows = read_rows().await;
    assert!(rows.len() >= 6, "{rows:?}");
    assert!(
        rows.iter()
            .all(|row| row == &(Some("policy:exclusive".to_owned()), 1)),
        "every admitted row must preserve exclusive_key and Skip(1): {rows:?}"
    );
    service.shutdown().await.unwrap();
}
