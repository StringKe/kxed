use super::{advance, occurrences, schedule};
use crate::support::{declaration, DatabaseFixture};
use kxed_task::storage::{CronScan, CronStore, TaskStore, TaskStoreError, MAX_STORED_TASK_BYTES};
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::ConnectionTrait;

#[tokio::test]
async fn database_clock_due_filter_and_declaration_filter_bound_the_scan() {
    let fixture = DatabaseFixture::new().await;
    let now = fixture.store.clock_unix_millis().await.unwrap();
    assert!(now > 0);
    let future = fixture
        .store
        .register_cron(schedule(now + 60_000))
        .await
        .unwrap();
    assert!(!fixture
        .store
        .advance_cron(advance(&future, Some(now + 61_000)))
        .await
        .unwrap());
    let mut unknown = schedule(0);
    unknown.task_type.version += 1;
    fixture.store.register_cron(unknown).await.unwrap();
    let eligible = fixture.store.register_cron(schedule(1)).await.unwrap();
    let batch = fixture
        .store
        .scan_cron(CronScan {
            declarations: vec![declaration()],
            limit: 1,
            excluded: Vec::new(),
        })
        .await
        .unwrap();
    assert!(batch.now_unix_millis >= now);
    assert_eq!(batch.schedules.len(), 1);
    assert_eq!(batch.schedules[0].admission.id, eligible.admission.id);
    let mut wrong = advance(&eligible, Some(1_000));
    wrong.task.task_type.version += 1;
    assert!(!fixture.store.advance_cron(wrong).await.unwrap());
    assert_eq!(
        fixture
            .store
            .get_cron(eligible.admission.id)
            .await
            .unwrap()
            .unwrap()
            .next_due_unix_millis,
        Some(1)
    );
}

#[tokio::test]
async fn invalid_requests_and_unknown_formats_fail_closed() {
    let fixture = DatabaseFixture::new().await;
    let mut invalid = schedule(0);
    invalid.input = vec![0_u8; MAX_STORED_TASK_BYTES + 1].into();
    assert!(matches!(
        fixture.store.register_cron(invalid).await,
        Err(TaskStoreError::InvalidRecord)
    ));
    let record = fixture.store.register_cron(schedule(0)).await.unwrap();
    let mut invalid = advance(&record, Some(0));
    assert_eq!(
        fixture.store.advance_cron(invalid.clone()).await,
        Err(TaskStoreError::InvalidRecord)
    );
    invalid.next_due_unix_millis = Some(1_000);
    invalid.task.idempotency = Some([1; 32]);
    assert_eq!(
        fixture.store.advance_cron(invalid).await,
        Err(TaskStoreError::InvalidRecord)
    );
    let mut query = occurrences(&record);
    query.limit = 33;
    assert!(matches!(
        fixture.store.cron_occurrences(query).await,
        Err(TaskStoreError::InvalidRecord)
    ));
    let corrupt = Query::update()
        .table("kxed_cron_schedules")
        .value("format_version", 99_i64)
        .and_where(Expr::col("namespace").eq(fixture.namespace.clone()))
        .to_owned();
    fixture.database.execute(&corrupt).await.unwrap();
    assert_eq!(
        fixture.store.health().await,
        Err(TaskStoreError::CorruptRecord)
    );
    assert!(matches!(
        fixture.store.get_cron(record.admission.id).await,
        Err(TaskStoreError::CorruptRecord)
    ));
    let corrupt_state = Query::update()
        .table("kxed_cron_schedules")
        .value("format_version", 1_i64)
        .value("state", 99_i64)
        .and_where(Expr::col("namespace").eq(fixture.namespace.clone()))
        .to_owned();
    fixture.database.execute(&corrupt_state).await.unwrap();
    assert_eq!(
        fixture.store.health().await,
        Err(TaskStoreError::CorruptRecord)
    );
    assert!(matches!(
        fixture.store.get_cron(record.admission.id).await,
        Err(TaskStoreError::CorruptRecord)
    ));
    assert_eq!(
        fixture
            .store
            .cancel_cron(
                record.admission.id,
                record.incarnation,
                std::time::Duration::from_secs(1),
                kxed_core::audit::Actor::system()
            )
            .await,
        Err(TaskStoreError::CorruptRecord)
    );
}
