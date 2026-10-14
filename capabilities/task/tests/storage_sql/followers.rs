use super::service_support::{settings, until_async, STORAGE_SETTLE};
use super::support::DatabaseFixture;
use kxed_core::plugin::PluginManager;
use kxed_core::AppCtxAccess as _;
use kxed_task::storage::TaskStore;
use kxed_task::{
    NormalTask, RetryPolicy, TaskCtx, TaskFailure, TaskHandle, TaskMode, TaskOrigin, TaskOutcome,
    TaskService, TaskSpec,
};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// 每个 handler 与钩子运行时追加一行，按执行先后排列。
#[derive(Default)]
struct Journal(Mutex<Vec<String>>);

impl Journal {
    fn push(context: &TaskCtx, line: String) {
        let journal = context.app().state::<Journal>().expect("journal state");
        journal.0.lock().unwrap().push(line);
    }

    fn lines(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }

    fn sorted(&self) -> Vec<String> {
        let mut lines = self.lines();
        lines.sort();
        lines
    }
}

#[derive(Serialize, Deserialize)]
struct Step {
    fail: bool,
}

impl TaskSpec for Step {
    type Output = ();
    type Error = String;
    const KEY: u64 = 44_501;
    const NAME: &'static str = "test.followers.step";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
    const FAILED_HOOK: bool = true;
}

impl NormalTask for Step {
    async fn run(self, _context: &TaskCtx) -> Result<(), String> {
        if self.fail {
            return Err("step failed".to_owned());
        }
        Ok(())
    }

    async fn failed(self, context: &TaskCtx, failure: TaskFailure<String>) {
        let TaskOrigin::Failed(parent) = context.origin() else {
            panic!("the failed hook runs with a Failed origin");
        };
        assert!(self.fail, "only the failing step reaches its hook");
        Journal::push(context, format!("failed:{parent}:{failure:?}"));
    }
}

#[derive(Serialize, Deserialize)]
struct Note {
    label: String,
}

fn note(label: &str) -> Note {
    Note {
        label: label.to_owned(),
    }
}

impl TaskSpec for Note {
    type Output = ();
    type Error = String;
    const KEY: u64 = 44_502;
    const NAME: &'static str = "test.followers.note";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 256;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for Note {
    async fn run(self, context: &TaskCtx) -> Result<(), String> {
        Journal::push(context, self.label);
        Ok(())
    }
}

async fn host(fixture: &DatabaseFixture) -> (TaskService, Arc<Journal>, PluginManager) {
    let mut manager = PluginManager::new();
    let journal = manager.provide(Journal::default()).unwrap();
    let store = Arc::new(fixture.store.clone());
    let service = TaskService::with_storage(settings(), manager.app_state(), store)
        .await
        .unwrap();
    service.register_normal::<Step>().unwrap();
    service.register_normal::<Note>().unwrap();
    (service, journal, manager)
}

async fn settled<T: TaskSpec>(handle: &TaskHandle<T>) -> Arc<TaskOutcome<T::Output, T::Error>> {
    tokio::time::timeout(STORAGE_SETTLE, super::service_support::settled(handle))
        .await
        .unwrap()
        .unwrap()
}

/// 后继随前一环的终态写入，前一环都已结算时库里没有未结束的记录，说明不会再有后继冒出来，日志就是全部执行。
async fn drained(fixture: &DatabaseFixture) {
    until_async(async || fixture.store.name_census().await.unwrap().is_empty()).await;
}

/// `.then` 只跟在 `Succeeded` 之后，`.catch` 只跟在 `Failed` 之后；失败的那条另外运行一次 failed 钩子。
#[tokio::test]
async fn then_follows_success_and_catch_follows_failure() {
    let fixture = DatabaseFixture::new().await;
    let (service, journal, _manager) = host(&fixture).await;
    let passed = service
        .submit(Step { fail: false })
        .then(note("then:passed"))
        .catch(note("catch:passed"))
        .await
        .unwrap();
    let failed = service
        .submit(Step { fail: true })
        .then(note("then:failed"))
        .catch(note("catch:failed"))
        .await
        .unwrap();
    assert_eq!(settled(&passed).await.as_ref(), &TaskOutcome::Succeeded(()));
    settled(&failed).await;
    drained(&fixture).await;
    let business = TaskFailure::Business("step failed".to_owned());
    let mut expected = vec![
        "catch:failed".to_owned(),
        format!("failed:{}:{business:?}", failed.id()),
        "then:passed".to_owned(),
    ];
    expected.sort();
    assert_eq!(journal.sorted(), expected);
    service.shutdown().await.unwrap();
}

/// 重试用尽后钩子只运行一次，拿到最终失败与原 Task 的 id。
#[tokio::test]
async fn the_failed_hook_runs_once_after_the_final_failure() {
    let fixture = DatabaseFixture::new().await;
    let (service, journal, _manager) = host(&fixture).await;
    let retry = RetryPolicy::fixed(2, Duration::from_millis(10)).idempotent();
    let failing = service
        .submit(Step { fail: true })
        .retry(retry)
        .await
        .unwrap();
    let exhausted = TaskFailure::RetryExhausted {
        attempts: 2,
        last: "step failed".to_owned(),
    };
    assert_eq!(
        settled(&failing).await.as_ref(),
        &TaskOutcome::Failed(exhausted.clone())
    );
    drained(&fixture).await;
    assert_eq!(
        journal.lines(),
        [format!("failed:{}:{exhausted:?}", failing.id())]
    );
    service.shutdown().await.unwrap();
}

/// 多次 `.then` 依次执行；链上一环失败时后面的环不再提交，`.catch` 接住这次失败。
#[tokio::test]
async fn a_chain_runs_in_order_and_stops_at_the_first_failure() {
    let fixture = DatabaseFixture::new().await;
    let (service, journal, _manager) = host(&fixture).await;
    service
        .submit(note("first"))
        .then(note("second"))
        .then(note("third"))
        .await
        .unwrap();
    until_async(async || journal.lines().len() == 3).await;
    assert_eq!(journal.lines(), ["first", "second", "third"]);
    drained(&fixture).await;

    journal.0.lock().unwrap().clear();
    service
        .submit(note("start"))
        .then(Step { fail: true })
        .then(note("never"))
        .catch(note("caught"))
        .await
        .unwrap();
    until_async(async || journal.lines().len() == 3).await;
    drained(&fixture).await;
    let lines = journal.sorted();
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert_eq!(lines[0], "caught");
    assert!(lines[1].starts_with("failed:"), "{lines:?}");
    assert_eq!(lines[2], "start");
    service.shutdown().await.unwrap();
}
