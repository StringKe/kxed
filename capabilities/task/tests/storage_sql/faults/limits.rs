use super::super::support::{admission, claim, declaration, DatabaseFixture};
use kxed_task::storage::{ClaimLimit, TaskClaim, TaskStore};
use kxed_task::TaskStatus;
use sea_orm::{ConnectionTrait, DbBackend};

/// 名额占用行的 `kind`，与存储里 `SLOT` 一致。
const SLOT_KIND: i64 = 6;

fn limited() -> TaskClaim {
    TaskClaim {
        limits: vec![ClaimLimit {
            group: declaration().kind,
            declarations: vec![declaration()],
            rate: None,
            global_concurrency: Some(1),
        }],
        ..claim(1)
    }
}

/// 领到记录后写名额占用行失败（存储触发器在写入时中止）：领取不返回这条记录，租约交还，记录回到 `Queued`，
/// 去掉故障后下一次领取照常领到。
#[tokio::test]
async fn sqlite_a_failed_slot_grant_returns_the_claimed_task_to_the_queue() {
    let fixture = DatabaseFixture::new().await;
    assert_eq!(fixture.database.get_database_backend(), DbBackend::Sqlite);
    let task = admission();
    fixture.store.admit(task.clone()).await.unwrap();
    fixture
        .database
        .execute_unprepared(&format!(
            "CREATE TRIGGER fail_slot_grant BEFORE INSERT ON kxed_task_control WHEN NEW.kind = {SLOT_KIND} BEGIN SELECT RAISE(ABORT, 'injected slot grant failure'); END"
        ))
        .await
        .unwrap();

    let claimed = fixture.store.claim(limited()).await.unwrap();
    assert!(claimed.is_empty(), "the Task ran without a slot");
    let record = fixture.store.get(task.id).await.unwrap().unwrap();
    assert_eq!((record.status, record.lease), (TaskStatus::Queued, None));

    fixture
        .database
        .execute_unprepared("DROP TRIGGER fail_slot_grant")
        .await
        .unwrap();
    let claimed = fixture.store.claim(limited()).await.unwrap();
    assert_eq!(claimed.len(), 1);
    assert_eq!(claimed[0].admission.id, task.id);
}
