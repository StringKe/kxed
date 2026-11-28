use super::support::{admission, claim, declaration, DatabaseFixture};
use bytes::Bytes;
use kxed_core::audit::Actor;
use kxed_runtime::task::storage::{
    CronAdmission, CronScan, CronStore, StoredTaskType, TaskStore, MAX_CRON_SCAN_EXCLUDED,
    MAX_STORE_DECLARATIONS,
};
use kxed_runtime::task::CronScheduleId;

/// 注册表放行的声明数上限必须能在一条领取或扫描语句里表达；目标声明放在最后，过滤条件的每一层都要参与匹配。
fn full_declarations() -> Vec<StoredTaskType> {
    let mut declarations = (1..MAX_STORE_DECLARATIONS)
        .map(|index| StoredTaskType {
            kind: 1_000 + index as u64,
            name: format!("limit_{index}"),
            version: 1,
        })
        .collect::<Vec<_>>();
    declarations.push(declaration());
    declarations
}

fn schedule_id() -> CronScheduleId {
    uuid::Uuid::new_v4().simple().to_string().parse().unwrap()
}

fn schedule(task_type: StoredTaskType) -> CronAdmission {
    CronAdmission {
        id: schedule_id(),
        task_type,
        input: Bytes::from_static(b"cron template"),
        fingerprint: *blake3::hash(b"cron template").as_bytes(),
        first_due_unix_ms: 0,
        actor: Actor::system(),
    }
}

#[tokio::test]
async fn claim_with_the_maximum_declaration_set_filters_exactly() {
    let fixture = DatabaseFixture::new().await;
    let wanted = admission();
    fixture.store.admit(wanted.clone()).await.unwrap();
    let mut unknown = admission();
    unknown.task_type.version += 1;
    fixture.store.admit(unknown).await.unwrap();
    let mut request = claim(1);
    request.declarations = full_declarations();
    let claimed = fixture.store.claim(request).await.unwrap();
    assert_eq!(
        claimed
            .iter()
            .map(|record| record.admission.id)
            .collect::<Vec<_>>(),
        vec![wanted.id]
    );
}

#[tokio::test]
async fn cron_scan_with_maximum_declarations_and_exclusions_filters_exactly() {
    let fixture = DatabaseFixture::new().await;
    let skipped = fixture
        .store
        .register_cron(schedule(declaration()))
        .await
        .unwrap();
    let due = fixture
        .store
        .register_cron(schedule(declaration()))
        .await
        .unwrap();
    let mut undeclared = declaration();
    undeclared.version += 1;
    fixture
        .store
        .register_cron(schedule(undeclared))
        .await
        .unwrap();
    let mut excluded = (1..MAX_CRON_SCAN_EXCLUDED)
        .map(|_| (schedule_id(), *uuid::Uuid::new_v4().as_bytes()))
        .collect::<Vec<_>>();
    excluded.push((skipped.admission.id, skipped.incarnation));
    let batch = fixture
        .store
        .scan_cron(CronScan {
            declarations: full_declarations(),
            limit: 8,
            excluded,
        })
        .await
        .unwrap();
    assert_eq!(
        batch
            .schedules
            .iter()
            .map(|record| record.admission.id)
            .collect::<Vec<_>>(),
        vec![due.admission.id]
    );
}
