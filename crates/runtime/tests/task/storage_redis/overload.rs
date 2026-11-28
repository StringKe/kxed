//! 服务器繁忙时带期限的接纳：长脚本期间返回 BUSY 映射为确定未写入的 `Overloaded`，`CLIENT PAUSE` 期间命令已发出而期限到达映射为结论未知的 `CommitUnknown`；恢复后用同一幂等键重提均只落一条记录。

use super::support::{admission, until, Fixture};
use fred::interfaces::{ClientLike, LuaInterface};
use fred::prelude::{Builder, Config};
use kxed_core::testing::{geometric_midpoint, EVENT_LIMIT, UNTESTED_DEADLINE};
use kxed_runtime::task::storage::{Inspection, TaskAdmission, TaskStore, TaskStoreError};
use kxed_runtime::task::TaskId;
use std::time::Duration;
use tokio::time::Instant;

/// 只读的忙循环：可以被 `SCRIPT KILL` 打断，最长跑满 `ARGV[1]` 毫秒。
const SPIN: &str = "local function now() local t = redis.call('TIME') return t[1] * 1000 + math.floor(t[2] / 1000) end local stop = now() + tonumber(ARGV[1]) while now() < stop do end return 1";
const SPIN_MS: &str = "50000";
const PAUSE: Duration = Duration::from_secs(3);

fn keyed(key: u8) -> TaskAdmission {
    let mut task = admission();
    task.idempotency = Some([key; 32]);
    task
}

fn fresh(task: &TaskAdmission) -> TaskAdmission {
    TaskAdmission {
        id: TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes()),
        ..task.clone()
    }
}

async fn present(fixture: &Fixture, id: TaskId) -> bool {
    !matches!(fixture.store.inspect(id).await.unwrap(), Inspection::Absent)
}

/// 同键重提返回已落地的那一条，再提一次仍是它；未落地的 id 读不到。
async fn lands_once(fixture: &Fixture, first: &TaskAdmission) {
    let second = fresh(first);
    let landed = fixture.store.admit(second.clone()).await.unwrap();
    assert!(landed == first.id || landed == second.id, "{landed}");
    assert_eq!(fixture.store.admit(fresh(first)).await.unwrap(), landed);
    let other = if landed == first.id {
        second.id
    } else {
        first.id
    };
    assert!(present(fixture, landed).await);
    assert!(!present(fixture, other).await);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL (task-kv round)"]
async fn a_busy_script_rejects_a_deadline_admission_as_not_written() {
    let fixture = Fixture::new().await;
    fixture.store.admit(admission()).await.unwrap();
    // Redis 7.0 参数为 `busy-reply-threshold`，Redis 6.2 参数为 `lua-time-limit`，`CONFIG GET` 对未知参数返回空列表。
    let mut name = "busy-reply-threshold";
    let mut threshold: Vec<String> = fixture
        .client
        .custom(fred::cmd!("CONFIG"), vec!["GET", name])
        .await
        .unwrap();
    if threshold.is_empty() {
        name = "lua-time-limit";
        threshold = fixture
            .client
            .custom(fred::cmd!("CONFIG"), vec!["GET", name])
            .await
            .unwrap();
    }
    let _: String = fixture
        .client
        .custom(fred::cmd!("CONFIG"), vec!["SET", name, "50"])
        .await
        .unwrap();
    let spinner = Builder::from_config(Config::from_url(&url()).unwrap())
        .build()
        .unwrap();
    let driver = spinner.init().await.unwrap();
    let spinning = tokio::spawn({
        let spinner = spinner.clone();
        async move {
            let spun: Result<i64, _> = spinner
                .eval(SPIN, Vec::<String>::new(), vec![SPIN_MS])
                .await;
            spun
        }
    });
    until(async || fixture.client.ping::<String>(None).await.is_err()).await;

    let first = keyed(1);
    let deadline = Instant::now() + UNTESTED_DEADLINE;
    let refused = fixture.store.admit_by(first.clone(), deadline).await;
    assert_eq!(refused, Err(TaskStoreError::Overloaded));

    let _: String = fixture
        .client
        .custom(fred::cmd!("SCRIPT"), vec!["KILL"])
        .await
        .unwrap();
    assert!(spinning.await.unwrap().is_err(), "the spin was killed");
    spinner.quit().await.unwrap();
    driver.await.unwrap().unwrap();
    let _: String = fixture
        .client
        .custom(fred::cmd!("CONFIG"), vec!["SET", name, &threshold[1]])
        .await
        .unwrap();
    assert!(!present(&fixture, first.id).await);
    lands_once(&fixture, &first).await;
    fixture.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL (task-kv round)"]
async fn a_deadline_admission_during_client_pause_is_bounded_and_converges_on_its_key() {
    let fixture = Fixture::new().await;
    fixture.store.admit(admission()).await.unwrap();
    let millis = PAUSE.as_millis().to_string();
    let _: String = fixture
        .client
        .custom(fred::cmd!("CLIENT"), vec!["PAUSE", millis.as_str(), "ALL"])
        .await
        .unwrap();
    let first = keyed(2);
    let started = Instant::now();
    let unknown = fixture
        .store
        .admit_by(first.clone(), started + PAUSE / 6)
        .await;
    assert_eq!(unknown, Err(TaskStoreError::CommitUnknown(first.id)));
    // 区分「按调用方期限返回」与「等到暂停结束」：两者相差 6 倍，上界取几何中点。
    assert!(
        started.elapsed() < geometric_midpoint(PAUSE / 6, PAUSE),
        "the deadline bounds the call"
    );
    tokio::time::timeout(EVENT_LIMIT, async {
        while fixture.store.health().await.is_err() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    lands_once(&fixture, &first).await;
    fixture.close().await;
}

fn url() -> String {
    std::env::var("KXED_TEST_TASK_REDIS_URL")
        .expect("KXED_TEST_TASK_REDIS_URL must select a dedicated Redis or Valkey instance")
        .replacen("valkey://", "redis://", 1)
}
