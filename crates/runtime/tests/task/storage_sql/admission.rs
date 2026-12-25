use super::support::{DatabaseFixture, admission};
use kxed_core::audit::{Actor, ActorIdKind};
use kxed_runtime::task::storage::{MAX_STORED_TASK_BYTES, SqlTaskStore, TaskStore, TaskStoreError};
use kxed_runtime::task::{TaskId, TaskStatus};
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::{ConnectionTrait, TransactionTrait};
use std::time::Duration;

/// 带期限准入的被测参数，不是等待事件的上限。
const LOCKED_ADMISSION_DEADLINE: Duration = Duration::from_secs(8);

#[tokio::test]
async fn admission_survives_reconnection_and_preserves_bytes() {
    let fixture = DatabaseFixture::new().await;
    let task = admission();
    assert_eq!(fixture.store.admit(task.clone()).await.unwrap(), task.id);
    let restored = fixture
        .reconnect()
        .await
        .get(task.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(restored.admission.input, task.input);
    assert_eq!(restored.admission.task_type, task.task_type);
    assert_eq!(restored.status, TaskStatus::Queued);
    assert!(restored.lease.is_none());
    assert!(restored.result.is_none());
}

#[tokio::test]
async fn concurrent_idempotent_admissions_return_one_durable_id() {
    let fixture = DatabaseFixture::new().await;
    let other = fixture.reconnect().await;
    let mut task = admission();
    task.idempotency = Some([7; 32]);
    let mut retry = task.clone();
    retry.id = TaskId::from_bytes([2; 16]);
    let (first, second) = tokio::join!(fixture.store.admit(task.clone()), other.admit(retry));
    assert_eq!(first.unwrap(), second.unwrap());
    task.fingerprint = [8; 32];
    assert_eq!(
        other.admit(task).await,
        Err(TaskStoreError::IdempotencyConflict)
    );
}

#[tokio::test]
async fn namespaces_isolate_identifiers_and_idempotency_keys() {
    let fixture = DatabaseFixture::new().await;
    let other = SqlTaskStore::new(
        fixture.database.clone(),
        format!("{}.other", fixture.namespace),
        ActorIdKind::BigInt,
    )
    .await
    .unwrap();
    let mut task = admission();
    task.idempotency = Some([3; 32]);
    fixture.store.admit(task.clone()).await.unwrap();
    assert!(other.get(task.id).await.unwrap().is_none());
    task.fingerprint = [4; 32];
    other.admit(task.clone()).await.unwrap();
    assert_ne!(
        fixture
            .store
            .get(task.id)
            .await
            .unwrap()
            .unwrap()
            .admission
            .fingerprint,
        other
            .get(task.id)
            .await
            .unwrap()
            .unwrap()
            .admission
            .fingerprint
    );
}

#[tokio::test]
async fn unsupported_format_fails_closed() {
    let fixture = DatabaseFixture::new().await;
    let task = admission();
    fixture.store.admit(task.clone()).await.unwrap();
    let statement = Query::update()
        .table("kxed_task_records")
        .value("format_version", 999_i64)
        .and_where(Expr::col("namespace").eq(fixture.namespace.clone()))
        .to_owned();
    fixture.database.execute(&statement).await.unwrap();
    assert_eq!(
        fixture.store.health().await,
        Err(TaskStoreError::CorruptRecord)
    );
    assert!(matches!(
        fixture.store.get(task.id).await,
        Err(TaskStoreError::CorruptRecord)
    ));
    assert!(
        fixture
            .store
            .claim(super::support::claim(1))
            .await
            .unwrap()
            .is_empty()
    );
}

/// 领取读到无法解码的行时只跳过这一行；limit 为 1 时同一次领取也要越过它领到后面的记录。
#[tokio::test]
async fn a_corrupt_row_is_skipped_and_the_next_row_is_claimed() {
    let fixture = DatabaseFixture::new().await;
    let corrupt = admission();
    let mut valid = admission();
    valid.due_unix_ms = 1;
    fixture.store.admit(corrupt.clone()).await.unwrap();
    fixture.store.admit(valid.clone()).await.unwrap();
    let damage = Query::update()
        .table("kxed_task_records")
        .value("fingerprint", "not-hex")
        .and_where(Expr::col("namespace").eq(fixture.namespace.clone()))
        .and_where(Expr::col("id").eq(corrupt.id.to_string()))
        .to_owned();
    fixture.database.execute(&damage).await.unwrap();
    let mut request = super::support::claim(1);
    request.limit = 1;
    let claimed = fixture.store.claim(request.clone()).await.unwrap();
    let claimed = claimed
        .iter()
        .map(|task| task.admission.id)
        .collect::<Vec<_>>();
    assert_eq!(claimed, vec![valid.id]);
    assert!(fixture.store.claim(request).await.unwrap().is_empty());
    assert!(matches!(
        fixture.store.get(corrupt.id).await,
        Err(TaskStoreError::CorruptRecord)
    ));
}

#[tokio::test]
async fn invalid_input_is_rejected_before_writing() {
    let fixture = DatabaseFixture::new().await;
    let mut task = admission();
    task.input = vec![0; MAX_STORED_TASK_BYTES + 1].into();
    assert_eq!(
        fixture.store.admit(task.clone()).await,
        Err(TaskStoreError::InvalidRecord)
    );
    assert!(fixture.store.get(task.id).await.unwrap().is_none());
    assert!(
        SqlTaskStore::new(
            fixture.database.clone(),
            "untrusted' namespace",
            ActorIdKind::BigInt
        )
        .await
        .is_err()
    );
}

#[tokio::test]
async fn expired_idempotency_keys_can_be_reused_without_waiting_for_pruning() {
    let fixture = DatabaseFixture::new().await;
    let mut task = admission();
    task.idempotency = Some([5; 32]);
    fixture.store.admit(task.clone()).await.unwrap();
    fixture
        .store
        .cancel(
            task.id,
            "cancelled".into(),
            std::time::Duration::from_secs(10),
            Actor::system(),
        )
        .await
        .unwrap();
    let expired = Query::update()
        .table("kxed_task_records")
        .value("expires", 1_i64)
        .and_where(Expr::col("namespace").eq(fixture.namespace.clone()))
        .to_owned();
    fixture.database.execute(&expired).await.unwrap();
    assert!(fixture.store.get(task.id).await.unwrap().is_none());
    let mut replacement = admission();
    replacement.idempotency = task.idempotency;
    replacement.fingerprint = [6; 32];
    assert_eq!(
        fixture.store.admit(replacement.clone()).await.unwrap(),
        replacement.id
    );
    assert!(fixture.store.get(task.id).await.unwrap().is_none());
}

#[tokio::test]
async fn sqlite_rolled_back_group_does_not_report_conflicts_against_its_own_rows() {
    let fixture = DatabaseFixture::new().await;
    assert!(
        fixture.url.starts_with("sqlite"),
        "services rounds leaves sqlite_ cases out of server rounds"
    );
    let first = admission();
    let mut conflicting = first.clone();
    conflicting.fingerprint = [9; 32];
    let poisoned = admission();
    let trigger = format!(
        "CREATE TRIGGER kxed_test_poison BEFORE INSERT ON kxed_task_records WHEN NEW.id = '{}' BEGIN SELECT RAISE(ABORT, 'poison'); END",
        poisoned.id
    );
    fixture.database.execute_unprepared(&trigger).await.unwrap();
    let (first_result, conflict, poisoned_result) = tokio::join!(
        fixture.store.admit(first.clone()),
        fixture.store.admit(conflicting.clone()),
        fixture.store.admit(poisoned),
    );
    assert_eq!(first_result, Err(TaskStoreError::Unavailable));
    assert_eq!(poisoned_result, Err(TaskStoreError::Unavailable));
    assert_eq!(conflict, Err(TaskStoreError::Unavailable));
    assert!(fixture.store.get(first.id).await.unwrap().is_none());
    assert_eq!(
        fixture.store.admit(conflicting.clone()).await,
        Ok(conflicting.id)
    );
}

/// 带期限的接纳在 COMMIT 前语句失败（等行锁超过会话的锁等待上限），事务随之回滚，返回 `Unavailable`。
/// 用行锁而不是触发器：在共享表上建触发器要拿元数据锁，会挡住并发用例的领取。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (PostgreSQL or MySQL)"]
async fn a_statement_failing_inside_a_deadline_admission_returns_unavailable() {
    let fixture = crate::support::row_lock_fixture().await;
    let task = admission();
    fixture.store.admit(task.clone()).await.unwrap();
    let lock = fixture.database.begin().await.unwrap();
    let hold = Query::update()
        .table("kxed_task_records")
        .value("input", b"locked".to_vec())
        .and_where(Expr::col("namespace").eq(fixture.namespace.clone()))
        .and_where(Expr::col("id").eq(task.id.to_string()))
        .to_owned();
    lock.execute(&hold).await.unwrap();
    let deadline = tokio::time::Instant::now() + LOCKED_ADMISSION_DEADLINE;
    let admitted = fixture.store.admit_by(task.clone(), deadline).await;
    lock.rollback().await.unwrap();
    assert_eq!(admitted, Err(TaskStoreError::Unavailable));
}

#[tokio::test]
async fn namespace_and_declaration_comparisons_are_case_sensitive() {
    let fixture = DatabaseFixture::new().await;
    let lower = SqlTaskStore::new(
        fixture.database.clone(),
        format!("case-{}", fixture.namespace),
        ActorIdKind::BigInt,
    )
    .await
    .unwrap();
    let upper = SqlTaskStore::new(
        fixture.database.clone(),
        format!("CASE-{}", fixture.namespace),
        ActorIdKind::BigInt,
    )
    .await
    .unwrap();
    let task = admission();
    lower.admit(task.clone()).await.unwrap();
    assert!(upper.get(task.id).await.unwrap().is_none());
    upper.admit(task.clone()).await.unwrap();
    let mut request = super::support::claim(1);
    request.declarations[0].name = request.declarations[0].name.to_ascii_uppercase();
    assert!(lower.claim(request).await.unwrap().is_empty());
}

#[tokio::test]
async fn unavailable_connections_return_redacted_errors() {
    let fixture = DatabaseFixture::new().await;
    fixture.store.health().await.unwrap();
    fixture.database.clone().close().await.unwrap();
    assert_eq!(
        fixture.store.health().await,
        Err(TaskStoreError::Unavailable)
    );
    assert_eq!(
        fixture.store.admit(admission()).await,
        Err(TaskStoreError::Unavailable)
    );
    assert_eq!(
        TaskStoreError::Unavailable.to_string(),
        "task storage is unavailable"
    );
    let disconnected = sea_orm::DatabaseConnection::default();
    assert!(matches!(
        SqlTaskStore::new(disconnected.clone(), "test", ActorIdKind::BigInt).await,
        Err(TaskStoreError::Unavailable)
    ));
    assert_eq!(
        SqlTaskStore::migrate(&disconnected, ActorIdKind::BigInt).await,
        Err(TaskStoreError::Unavailable)
    );
}
