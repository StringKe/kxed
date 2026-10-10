use super::service_support::{settings, STORAGE_SETTLE};
use super::support::DatabaseFixture;
use kxed_core::plugin::PluginManager;
use kxed_core::AppCtxAccess as _;
use kxed_task::storage::{Inspection, TaskStore};
use kxed_task::{
    DeadLetterQuery, NormalTask, RetryPolicy, TaskControlError, TaskCtx, TaskFailure, TaskHandle,
    TaskMode, TaskOutcome, TaskRegistrationError, TaskService, TaskSpec, TaskStatus,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[derive(Default)]
struct Cure(AtomicBool);

#[derive(Clone, Serialize, Deserialize)]
struct Doomed;

impl TaskSpec for Doomed {
    type Output = ();
    type Error = String;
    const KEY: u64 = 44_401;
    const IDENTITY: &'static str = "test.dead-letter.doomed";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
    const DEAD_LETTER: bool = true;
}

impl NormalTask for Doomed {
    async fn run(self, context: &TaskCtx) -> Result<(), String> {
        let cure = context.app().state::<Cure>().expect("cure state");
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
    const IDENTITY: &'static str = "test.dead-letter.plain";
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

/// 声明了死信的类型重试用尽后落成 `Dead`，结果仍是失败；未声明的类型照旧是 `Failed`。
/// 重投接纳一条新 Task 并让旧 id 读作不存在，幂等键随之指向新记录。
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
    assert_eq!(page.letters[0].name, Doomed::IDENTITY);
    assert_eq!(page.next, None);
    let filtered = DeadLetterQuery {
        name: Some(Plain::IDENTITY.to_owned()),
        ..DeadLetterQuery::default()
    };
    assert!(service
        .dead_letters(filtered)
        .await
        .unwrap()
        .letters
        .is_empty());

    cure.0.store(true, Ordering::Release);
    let requeued = service.requeue_dead(doomed.id()).await.unwrap();
    assert_ne!(requeued, doomed.id());
    assert!(matches!(
        fixture.store.inspect(doomed.id()).await.unwrap(),
        Inspection::Absent
    ));
    let replacement = service.lookup::<Doomed>(requeued).await.unwrap();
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
    service.shutdown().await.unwrap();
}

/// 全量重放只取所选声明的死信，每条接纳一个新 TaskId，重放完死信列表为空。
#[tokio::test]
async fn requeue_all_dead_replays_every_dead_letter_of_the_declaration() {
    let fixture = DatabaseFixture::new().await;
    let (service, cure, _manager) = host(&fixture).await;
    let mut doomed = Vec::new();
    for key in ["first", "second"] {
        let handle = service
            .submit(Doomed)
            .max_result(128)
            .key(key)
            .retry(RetryPolicy::fixed(2, Duration::from_millis(10)).idempotent())
            .await
            .unwrap();
        settled(&handle).await;
        doomed.push(handle.id());
    }
    assert_eq!(
        service.requeue_all_dead(Some(Plain::IDENTITY)).await,
        Ok(Vec::new())
    );
    cure.0.store(true, Ordering::Release);
    let requeued = service
        .requeue_all_dead(Some(Doomed::IDENTITY))
        .await
        .unwrap();
    assert_eq!(requeued.len(), 2);
    assert!(requeued.iter().all(|id| !doomed.contains(id)));
    for id in requeued {
        let replacement = service.lookup::<Doomed>(id).await.unwrap();
        assert_eq!(
            settled(&replacement).await.as_ref(),
            &TaskOutcome::Succeeded(())
        );
    }
    assert!(service
        .dead_letters(DeadLetterQuery::default())
        .await
        .unwrap()
        .letters
        .is_empty());
    service.shutdown().await.unwrap();
}

/// 死信需要持久存储，内存模式在注册时拒绝；内存模式的死信查询与清理是空操作。
#[tokio::test]
async fn dead_letter_declarations_require_durable_storage() {
    let service = TaskService::new(settings()).unwrap();
    assert_eq!(
        service.register_normal::<Doomed>(),
        Err(TaskRegistrationError::DeadLetterRequiresDurable { key: Doomed::KEY })
    );
    service.register_normal::<Plain>().unwrap();
    assert!(service
        .dead_letters(DeadLetterQuery::default())
        .await
        .unwrap()
        .letters
        .is_empty());
    assert_eq!(service.purge_dead(Vec::new()).await, Ok(0));
    assert_eq!(service.requeue_all_dead(None).await, Ok(Vec::new()));
    service.shutdown().await.unwrap();
}
