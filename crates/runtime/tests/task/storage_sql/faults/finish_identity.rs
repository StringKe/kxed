use super::{until, DatabaseFixture, FaultStore, Host};
use bytes::Bytes;
use kxed_runtime::task::storage::{TaskLease, TaskStore};
use kxed_runtime::task::{NormalTask, TaskCtx, TaskFuture, TaskMode, TaskSpec, TaskStatus};
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::ConnectionTrait;
use std::sync::atomic::Ordering;
use std::sync::Arc;

pub(super) type FinishRace =
    Box<dyn FnOnce(TaskLease, TaskStatus, Bytes) -> TaskFuture<'static, ()> + Send>;

#[derive(serde::Serialize, serde::Deserialize)]
struct SameResult;

impl TaskSpec for SameResult {
    type Output = u32;
    type Error = String;
    const KEY: u64 = 44_390;
    const NAME: &'static str = "test.same-result";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for SameResult {
    async fn run(self, _: &TaskCtx) -> Result<u32, String> {
        Ok(17)
    }
}

const COUNTED: &str = "kxed_task_terminal_total{mode=\"normal\",state=\"succeeded\"} 1\n";

#[tokio::test]
async fn an_unknown_finish_does_not_count_an_identical_result_from_a_new_owner() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let database = fixture.database.clone();
    let namespace = fixture.namespace.clone();
    let winner = fixture.reconnect().await;
    let metrics = Arc::new(std::sync::Mutex::new(String::new()));
    let captured = metrics.clone();
    let first = store.clone();
    *store.finish_race.lock().unwrap() = Some(Box::new(move |lease, status, result| {
        Box::pin(async move {
            first.fail_claims.store(usize::MAX, Ordering::Release);
            // 同时推进到期时间，避免等待真实租期时先触发本机续租。
            let update = Query::update()
                .table("kxed_task_records")
                .value("lease_until", 1_i64)
                .value("due_unix_ms", 0_i64)
                .and_where(Expr::col("namespace").eq(namespace))
                .and_where(Expr::col("id").eq(lease.id.to_string()))
                .to_owned();
            assert_eq!(database.execute(&update).await.unwrap().rows_affected(), 1);
            let observer = winner.clone();
            let second = Host::with_settings(Arc::new(winner), 2, super::untimed_settings()).await;
            second.service.register_normal::<SameResult>().unwrap();
            until(|| second.service.render_metrics().contains(COUNTED)).await;
            second.service.shutdown().await.unwrap();
            *captured.lock().unwrap() = second.service.render_metrics();
            let snapshot = observer.inspect(lease.id).await.unwrap().found().unwrap();
            assert_eq!(snapshot.status, status);
            assert_eq!(snapshot.result, Some(result));
            assert!(snapshot.settled_generation.unwrap() > lease.generation);
        })
    }));
    let host = Host::with_settings(store.clone(), 1, super::untimed_settings()).await;
    host.service.register_normal::<SameResult>().unwrap();
    let task = host
        .service
        .submit(SameResult)
        .max_result(128)
        .await
        .unwrap();
    until(|| store.finish_calls.load(Ordering::Acquire) >= 2).await;
    host.service.shutdown().await.unwrap();
    assert!(metrics.lock().unwrap().contains(COUNTED));
    assert!(!host.service.render_metrics().contains(COUNTED));
    let snapshot = fixture
        .store
        .inspect(task.id())
        .await
        .unwrap()
        .found()
        .unwrap();
    assert_eq!(snapshot.status, TaskStatus::Succeeded);
    assert!(snapshot.settled_generation.unwrap() > 1);
}
