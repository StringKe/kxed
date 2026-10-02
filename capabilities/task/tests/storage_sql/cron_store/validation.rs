use super::{advance, occurrences, schedule};
use crate::support::{declaration, DatabaseFixture};
use kxed_task::storage::{CronScan, CronStore, TaskStore, TaskStoreError, MAX_STORED_TASK_BYTES};
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::{ConnectionTrait, DbBackend, TransactionTrait};
use std::time::Duration;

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
async fn a_corrupt_due_row_is_reported_by_key_and_leaves_the_rest_of_the_scan_intact() {
    let fixture = DatabaseFixture::new().await;
    let healthy = fixture.store.register_cron(schedule(0)).await.unwrap();
    let victim = fixture.store.register_cron(schedule(0)).await.unwrap();
    let scan = |excluded| CronScan {
        declarations: vec![declaration()],
        limit: 8,
        excluded,
    };
    let damage = |column: &'static str, value: String| {
        Query::update()
            .table("kxed_cron_schedules")
            .value(column, value)
            .and_where(Expr::col("namespace").eq(fixture.namespace.clone()))
            .and_where(Expr::col("id").eq(victim.admission.id.to_string()))
            .to_owned()
    };
    let victim_key = (victim.admission.id, victim.incarnation);
    fixture
        .database
        .execute(&damage("fingerprint", "zz".into()))
        .await
        .unwrap();
    let due = fixture.store.scan_cron(scan(Vec::new())).await.unwrap();
    let ids: Vec<_> = due.schedules.iter().map(|due| due.admission.id).collect();
    assert_eq!(ids, vec![healthy.admission.id]);
    assert_eq!(due.corrupt, vec![victim_key]);
    let due = fixture
        .store
        .scan_cron(scan(vec![victim_key]))
        .await
        .unwrap();
    assert_eq!(due.schedules.len(), 1);
    assert!(due.corrupt.is_empty());
    fixture
        .database
        .execute(&damage("incarnation", "not-hex".into()))
        .await
        .unwrap();
    assert_eq!(
        fixture.store.scan_cron(scan(Vec::new())).await.err(),
        Some(TaskStoreError::CorruptRecord)
    );
    let repair = damage("incarnation", const_hex::encode(victim.incarnation));
    fixture.database.execute(&repair).await.unwrap();
    let repair = damage(
        "fingerprint",
        const_hex::encode(victim.admission.fingerprint),
    );
    fixture.database.execute(&repair).await.unwrap();
    let due = fixture.store.scan_cron(scan(Vec::new())).await.unwrap();
    assert_eq!(due.schedules.len(), 2);
    assert!(due.corrupt.is_empty());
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

/// 推进在计划行锁上越过调用方期限：事务继续到提交，同一推进的重试按游标返回 false。
#[tokio::test]
async fn an_advance_past_its_caller_deadline_still_commits() {
    let fixture = DatabaseFixture::new().await;
    if fixture.database.get_database_backend() == DbBackend::Sqlite {
        eprintln!("SKIP: SQLite serializes writers and has no row locks to wait on");
        return;
    }
    let record = fixture.store.register_cron(schedule(0)).await.unwrap();
    let blocker = fixture.database.begin().await.unwrap();
    let lock = Query::select()
        .column("id")
        .from("kxed_cron_schedules")
        .and_where(Expr::col("namespace").eq(fixture.namespace.clone()))
        .and_where(Expr::col("id").eq(record.admission.id.to_string()))
        .lock_exclusive()
        .to_owned();
    assert!(blocker.query_one(&lock).await.unwrap().is_some());
    let request = advance(&record, Some(1_000));
    let advanced = fixture.store.advance_cron(request.clone());
    assert!(tokio::time::timeout(Duration::from_millis(300), advanced)
        .await
        .is_err());
    blocker.rollback().await.unwrap();
    tokio::time::timeout(Duration::from_secs(4), async {
        while fixture
            .store
            .cron_occurrences(occurrences(&record))
            .await
            .unwrap()
            .is_empty()
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the abandoned advance was rolled back");
    assert!(!fixture.store.advance_cron(request).await.unwrap());
}
