use super::service_support::{STORAGE_SETTLE, settings};
use super::support::DatabaseFixture;
use kxed_core::AppCtxAccess as _;
use kxed_core::plugin::PluginManager;
use kxed_runtime::task::storage::{Inspection, TaskStore};
use kxed_runtime::task::{
    DeadLetterQuery, DeadLetterReplay, NormalTask, ParseTaskIdError, RetryPolicy, TaskControlError,
    TaskCtx, TaskFailure, TaskHandle, TaskId, TaskMode, TaskOutcome, TaskRegisterError,
    TaskService, TaskSpec, TaskStatus,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

#[derive(Default)]
struct Cure(AtomicBool);

#[derive(Clone, Serialize, Deserialize)]
struct Doomed;

impl TaskSpec for Doomed {
    type Output = ();
    type Error = String;
    const KEY: u64 = 44_401;
    const NAME: &'static str = "test.dead-letter.doomed";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
    const DEAD_LETTER: bool = true;
}

impl NormalTask for Doomed {
    async fn run(self, ctx: &TaskCtx) -> Result<(), String> {
        let cure = ctx.app().state::<Cure>().expect("cure state");
        if cure.0.load(Ordering::Acquire) {
            return Ok(());
        }
        Err("doomed".to_owned())
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Plain;

impl TaskSpec for Plain {
    type Output = ();
    type Error = String;
    const KEY: u64 = 44_402;
    const NAME: &'static str = "test.dead-letter.plain";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for Plain {
    async fn run(self, _context: &TaskCtx) -> Result<(), String> {
        Err("plain".to_owned())
    }
}

async fn host(fixture: &DatabaseFixture) -> (TaskService, Arc<Cure>, PluginManager) {
    let mut manager = PluginManager::new();
    let cure = manager.provide(Cure::default()).unwrap();
    let store = Arc::new(fixture.store.clone());
    let service = TaskService::with_storage(settings(), manager.app_state(), store)
        .await
        .unwrap();
    service.register_normal::<Doomed>().unwrap();
    service.register_normal::<Plain>().unwrap();
    (service, cure, manager)
}

async fn settled<T: TaskSpec>(handle: &TaskHandle<T>) -> Arc<TaskOutcome<T::Output, T::Error>> {
    tokio::time::timeout(STORAGE_SETTLE, super::service_support::settled(handle))
        .await
        .unwrap()
        .unwrap()
}

/// 启用死信的任务类型在重试耗尽后转为 `Dead` 且结果为失败，未启用类型转为 `Failed`；重投接纳新任务并移除原记录，幂等键随之指向新记录。
#[tokio::test]
async fn exhausted_dead_letter_tasks_become_dead_and_requeue_into_a_new_task() {
    let fixture = DatabaseFixture::new().await;
    let (service, cure, _manager) = host(&fixture).await;
    let doomed = service
        .submit(Doomed)
        .max_result(128)
        .key("doomed")
        .retry(RetryPolicy::fixed(2, Duration::from_millis(10)).idempotent())
        .await
        .unwrap();
    let plain = service
        .submit(Plain)
        .max_result(128)
        .key("plain")
        .retry(RetryPolicy::fixed(2, Duration::from_millis(10)).idempotent())
        .await
        .unwrap();
    assert!(matches!(
        settled(&doomed).await.as_ref(),
        TaskOutcome::Failed(TaskFailure::RetryExhausted { attempts: 2, .. })
    ));
    settled(&plain).await;
    assert_eq!(doomed.status().await.unwrap(), TaskStatus::Dead);
    assert_eq!(plain.status().await.unwrap(), TaskStatus::Failed);

    let page = service
        .dead_letters(DeadLetterQuery::default())
        .await
        .unwrap();
    assert_eq!(page.letters.len(), 1);
    assert_eq!(page.letters[0].id, doomed.id());
    assert_eq!(page.letters[0].name, Doomed::NAME);
    assert_eq!(page.next, None);
    let filtered = DeadLetterQuery {
        name: Some(Plain::NAME.to_owned()),
        ..DeadLetterQuery::default()
    };
    assert!(
        service
            .dead_letters(filtered)
            .await
            .unwrap()
            .letters
            .is_empty()
    );

    cure.0.store(true, Ordering::Release);
    let text = doomed.id().to_string();
    let requeued = service.requeue_dead(&text).await.unwrap();
    assert_ne!(requeued, doomed.id());
    assert!(matches!(
        fixture.store.inspect(doomed.id()).await.unwrap(),
        Inspection::Absent
    ));
    let replacement = service.lookup_task::<Doomed>(requeued).await.unwrap();
    assert_eq!(
        settled(&replacement).await.as_ref(),
        &TaskOutcome::Succeeded(())
    );
    let resubmitted = service
        .submit(Doomed)
        .max_result(128)
        .key("doomed")
        .retry(RetryPolicy::fixed(2, Duration::from_millis(10)).idempotent())
        .await
        .unwrap();
    assert_eq!(resubmitted.id(), requeued);
    assert_eq!(
        service.requeue_dead(doomed.id()).await,
        Err(TaskControlError::NotFound)
    );
    assert_eq!(
        service.requeue_dead(plain.id()).await,
        Err(TaskControlError::NotFound)
    );
    assert!(matches!(
        service.requeue_dead("not-a-task-id").await,
        Err(TaskControlError::InvalidId(ParseTaskIdError { .. }))
    ));
    assert!(matches!(
        service.purge_dead([text.as_str(), "not-a-task-id"]).await,
        Err(TaskControlError::InvalidId(ParseTaskIdError { .. }))
    ));
    service.shutdown().await.unwrap();
}

/// 死信需要持久存储，内存模式在注册时拒绝；内存模式的死信查询与清理是空操作。
#[tokio::test]
async fn dead_letter_declarations_require_durable_storage() {
    let service = TaskService::new(settings()).unwrap();
    assert_eq!(
        service.register_normal::<Doomed>(),
        Err(TaskRegisterError::DeadLetterRequiresDurable { key: Doomed::KEY })
    );
    service.register_normal::<Plain>().unwrap();
    assert!(
        service
            .dead_letters(DeadLetterQuery::default())
            .await
            .unwrap()
            .letters
            .is_empty()
    );
    assert_eq!(service.purge_dead(Vec::<TaskId>::new()).await, Ok(0));
    assert_eq!(
        service
            .requeue_dead_letters(DeadLetterQuery::default())
            .await,
        Ok(DeadLetterReplay::default())
    );
    service.shutdown().await.unwrap();
}
