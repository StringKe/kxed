use super::service_support::{settings, STORAGE_SETTLE};
use super::support::DatabaseFixture;
use kxed_core::{CallFailure, FailureClass};
use kxed_task::{
    DeadLetterFailure, DeadLetterQuery, NormalTask, RetryPolicy, TaskCtx, TaskHandle, TaskMode,
    TaskService, TaskSpec,
};
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// 可重试的拒绝是 `upstream_busy`，其余是 `card_declined`。
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Refusal {
    retryable: bool,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "refused with {}", self.code())
    }
}

impl std::error::Error for Refusal {}

impl CallFailure for Refusal {
    fn code(&self) -> &'static str {
        if self.retryable {
            "upstream_busy"
        } else {
            "card_declined"
        }
    }

    fn class(&self) -> FailureClass {
        if self.retryable {
            FailureClass::NotExecuted
        } else {
            FailureClass::Settled
        }
    }
}

/// 业务错误实现 `CallFailure`：死信 code 取业务 code。
#[derive(Clone, Serialize, Deserialize)]
struct Refused {
    retryable: bool,
}

impl TaskSpec for Refused {
    type Output = ();
    type Error = Refusal;
    const KEY: u64 = 44_421;
    const IDENTITY: &'static str = "test.dead-letter.refused";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
    const DEAD_LETTER: bool = true;

    fn call_failure(error: &Refusal) -> Option<&(dyn CallFailure + 'static)> {
        Some(error)
    }
}

impl NormalTask for Refused {
    async fn run(self, _context: &TaskCtx) -> Result<(), Refusal> {
        Err(Refusal {
            retryable: self.retryable,
        })
    }
}

/// 业务错误没有 `CallFailure`：死信 code 取 Task 结局，文本给出固定的说明。
#[derive(Clone, Serialize, Deserialize)]
struct Unclassified;

impl TaskSpec for Unclassified {
    type Output = ();
    type Error = String;
    const KEY: u64 = 44_422;
    const IDENTITY: &'static str = "test.dead-letter.unclassified";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
    const DEAD_LETTER: bool = true;
}

impl NormalTask for Unclassified {
    async fn run(self, _context: &TaskCtx) -> Result<(), String> {
        Err("unclassified".to_owned())
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Panicking;

impl TaskSpec for Panicking {
    type Output = ();
    type Error = String;
    const KEY: u64 = 44_423;
    const IDENTITY: &'static str = "test.dead-letter.panicking";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
    const DEAD_LETTER: bool = true;
}

impl NormalTask for Panicking {
    async fn run(self, _context: &TaskCtx) -> Result<(), String> {
        panic!("intentional dead-letter panic")
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Stalled;

impl TaskSpec for Stalled {
    type Output = ();
    type Error = String;
    const KEY: u64 = 44_424;
    const IDENTITY: &'static str = "test.dead-letter.stalled";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
    const DEAD_LETTER: bool = true;
}

impl NormalTask for Stalled {
    async fn run(self, _context: &TaskCtx) -> Result<(), String> {
        std::future::pending().await
    }
}

async fn settled<T: TaskSpec>(handle: &TaskHandle<T>) {
    tokio::time::timeout(STORAGE_SETTLE, super::service_support::settled(handle))
        .await
        .unwrap()
        .unwrap();
}

async fn failure_of(service: &TaskService, name: &str) -> DeadLetterFailure {
    let query = DeadLetterQuery {
        name: Some(name.to_owned()),
        ..DeadLetterQuery::default()
    };
    let page = service.dead_letters(query).await.unwrap();
    assert_eq!(page.letters.len(), 1, "{name}: {page:?}");
    page.letters[0].failure.clone().expect(name)
}

fn expected(code: &'static str, message: &str) -> DeadLetterFailure {
    DeadLetterFailure {
        code,
        message: message.to_owned(),
    }
}

/// 每种进死信的结局都给出可读的 code 与文本：业务 code 优先，没有业务 code 时取 Task 结局的 code。
#[tokio::test]
async fn each_dead_letter_outcome_reports_its_failure_code_and_message() {
    let fixture = DatabaseFixture::new().await;
    let store = std::sync::Arc::new(fixture.store.clone());
    let service = TaskService::with_storage(settings(), Default::default(), store)
        .await
        .unwrap();
    service.register_normal::<Refused>().unwrap();
    service.register_normal::<Unclassified>().unwrap();
    service.register_normal::<Panicking>().unwrap();
    service.register_normal::<Stalled>().unwrap();
    let twice = RetryPolicy::fixed(2, Duration::from_millis(10)).idempotent();

    let declined = service
        .submit(Refused { retryable: false })
        .retry(twice)
        .await
        .unwrap();
    settled(&declined).await;
    assert_eq!(
        failure_of(&service, Refused::IDENTITY).await,
        expected("card_declined", "Task failed: refused with card_declined")
    );
    service.purge_dead(vec![declined.id()]).await.unwrap();

    let busy = service
        .submit(Refused { retryable: true })
        .retry(twice)
        .await
        .unwrap();
    settled(&busy).await;
    assert_eq!(
        failure_of(&service, Refused::IDENTITY).await,
        expected(
            "upstream_busy",
            "Task exhausted 2 attempts: refused with upstream_busy"
        )
    );

    let unclassified = service.submit(Unclassified).retry(twice).await.unwrap();
    settled(&unclassified).await;
    assert_eq!(
        failure_of(&service, Unclassified::IDENTITY).await,
        expected(
            "task_retry_exhausted",
            "Task exhausted 2 attempts: business error without CallFailure"
        )
    );

    let panicked = service.submit(Panicking).await.unwrap();
    settled(&panicked).await;
    assert_eq!(
        failure_of(&service, Panicking::IDENTITY).await,
        expected("task_panicked", "Task panicked")
    );

    let timed_out = service
        .submit(Stalled)
        .retry(RetryPolicy::none().with_attempt_timeout(Duration::from_millis(50)))
        .await
        .unwrap();
    settled(&timed_out).await;
    assert_eq!(
        failure_of(&service, Stalled::IDENTITY).await,
        expected("task_attempt_timeout", "Task attempt 0 timed out")
    );
    service.shutdown().await.unwrap();
}
