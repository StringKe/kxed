use crate::task::idempotency::Fingerprint;
use crate::task::storage::{BeginWrite, SqlTaskStore, SqlTaskStoreConfig};
use crate::task::{
    DEFAULT_TASK_QUEUE, InstanceTrigger, NormalTask, QueueSettings, TaskCtx, TaskMode, TaskOptions,
    TaskOrigin, TaskService, TaskSettings, TaskSpec, TaskStatus, TaskSubmitError,
};
use bytes::Bytes;
use kxed_core::RequestContext;
use kxed_core::plugin::AppState;
use sea_orm::Database;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::time::{sleep, timeout};

static CHAIN_LOG: Mutex<Vec<(u8, u8)>> = Mutex::new(Vec::new());

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct Step {
    group: u8,
    op: u8,
}

impl TaskSpec for Step {
    type Output = ();
    type Error = String;
    const KEY: u64 = 320_923;
    const NAME: &'static str = "test.k023.step";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 1024;
    const MAX_ENCODED_RESULT_BYTES: usize = 512;
}

impl NormalTask for Step {
    async fn run(self, _: &TaskCtx) -> Result<(), String> {
        CHAIN_LOG.lock().unwrap().push((self.group, self.op));
        if self.op == 9 {
            Err("fail".into())
        } else {
            Ok(())
        }
    }
}

#[test]
fn plain_task_digest_matches_legacy_v1_encoding() {
    let payload = Bytes::from_static(b"invoice-payload");
    let options = TaskOptions::default().with_timeout(Duration::from_secs(30));
    let fp = Fingerprint::from_parts(
        Step::KEY,
        Step::VERSION,
        Step::MODE,
        &payload,
        TaskOrigin::Instance(InstanceTrigger::Now),
        &options,
    );
    let legacy = blake3::derive_key(
        "kxed.task.storage.admission.v1",
        &postcard::to_stdvec(&fp).unwrap(),
    );
    assert_eq!(fp.admission_digest().unwrap(), legacy);
}

#[tokio::test]
async fn idempotency_covers_entire_chain_and_ignores_trace_and_request_id() {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("k023.db").display());
    let config = SqlTaskStoreConfig {
        url: url.clone().into(),
        namespace: "k023".into(),
        ..Default::default()
    };
    let store = Arc::new(SqlTaskStore::connect(&config).await.unwrap());
    let db = Database::connect(url).await.unwrap();

    let settings = TaskSettings {
        queues: vec![QueueSettings::new(DEFAULT_TASK_QUEUE, 1).with_consume(false)],
        ..Default::default()
    };
    let service = TaskService::with_storage(settings, Default::default(), store.clone())
        .await
        .unwrap();
    service.register_normal::<Step>().unwrap();

    // 同链在不同 request_id 下重提：复用原句柄
    let req_a = RequestContext::new("req-a", AppState::default());
    let req_b = RequestContext::new("req-b", AppState::default());
    let h1 = kxed_core::audit::within_request(req_a, async {
        service
            .submit(Step { group: 1, op: 0 })
            .key("k-same")
            .then(Step { group: 1, op: 1 })
            .catch(Step { group: 1, op: 5 })
            .await
            .unwrap()
    })
    .await;
    let h2 = kxed_core::audit::within_request(req_b, async {
        service
            .submit(Step { group: 1, op: 0 })
            .key("k-same")
            .then(Step { group: 1, op: 1 })
            .catch(Step { group: 1, op: 5 })
            .await
            .unwrap()
    })
    .await;
    assert_eq!(h1.id(), h2.id());

    // 改 .then / 删 .then / 加 .then / 改 .catch / 交换顺序 / 改深层链尾 / 事务内改链，全部报冲突
    let check_conflict = |res: Result<_, TaskSubmitError>, label: &str| {
        assert!(
            matches!(res, Err(TaskSubmitError::IdempotencyConflict)),
            "{label} should report IdempotencyConflict"
        );
    };
    check_conflict(
        service
            .submit(Step { group: 1, op: 0 })
            .key("k-same")
            .then(Step { group: 1, op: 2 })
            .catch(Step { group: 1, op: 5 })
            .await,
        "change_then",
    );
    check_conflict(
        service
            .submit(Step { group: 1, op: 0 })
            .key("k-same")
            .catch(Step { group: 1, op: 5 })
            .await,
        "remove_then",
    );
    check_conflict(
        service
            .submit(Step { group: 1, op: 0 })
            .key("k-same")
            .then(Step { group: 1, op: 1 })
            .catch(Step { group: 1, op: 6 })
            .await,
        "change_catch",
    );

    // 交换两个 .then 的顺序
    let swap_h = service
        .submit(Step { group: 2, op: 0 })
        .key("k-swap")
        .then(Step { group: 2, op: 1 })
        .then(Step { group: 2, op: 2 })
        .await
        .unwrap();
    check_conflict(
        service
            .submit(Step { group: 2, op: 0 })
            .key("k-swap")
            .then(Step { group: 2, op: 2 })
            .then(Step { group: 2, op: 1 })
            .await,
        "swap_then",
    );
    // 改深层链尾（事务内）
    let tx = db.begin_write().await.unwrap();
    check_conflict(
        service
            .submit(Step { group: 2, op: 0 })
            .key("k-swap")
            .then(Step { group: 2, op: 1 })
            .then(Step { group: 2, op: 3 })
            .within(&tx)
            .await,
        "change_tail_within_tx",
    );
    tx.commit().await.unwrap();

    // 从无到有添加 .then / .catch
    let plain_h = service
        .submit(Step { group: 3, op: 0 })
        .key("k-plain")
        .await
        .unwrap();
    check_conflict(
        service
            .submit(Step { group: 3, op: 0 })
            .key("k-plain")
            .then(Step { group: 3, op: 1 })
            .await,
        "add_then",
    );
    check_conflict(
        service
            .submit(Step { group: 3, op: 0 })
            .key("k-plain")
            .catch(Step { group: 3, op: 1 })
            .await,
        "add_catch",
    );

    // 启动消费者，验证原链各只执行一次
    let consumer =
        TaskService::with_storage(TaskSettings::default(), Default::default(), store.clone())
            .await
            .unwrap();
    consumer.register_normal::<Step>().unwrap();
    const DRAIN_LIMIT: Duration = Duration::from_secs(5);
    timeout(DRAIN_LIMIT, async {
        while service
            .backlog()
            .await
            .unwrap()
            .iter()
            .any(|b| b.unfinished > 0)
        {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();

    assert_eq!(h1.status().await.unwrap(), TaskStatus::Succeeded);
    assert_eq!(swap_h.status().await.unwrap(), TaskStatus::Succeeded);
    assert_eq!(plain_h.status().await.unwrap(), TaskStatus::Succeeded);
    {
        let log = CHAIN_LOG.lock().unwrap();
        let ops = |g: u8| {
            log.iter()
                .filter(|(group, _)| *group == g)
                .map(|(_, op)| *op)
                .collect::<Vec<_>>()
        };
        assert_eq!(ops(1), vec![0, 1]);
        assert_eq!(ops(2), vec![0, 1, 2]);
        assert_eq!(ops(3), vec![0]);
    }

    consumer.shutdown().await.unwrap();
    service.shutdown().await.unwrap();
}
