use super::support::{admission, claim, DatabaseFixture};
use kxed_runtime::task::storage::{
    StoredTaskType, TaskAdmission, TaskClaim, TaskStore, MAX_STORE_DECLARATIONS,
};
use kxed_runtime::task::TaskPriority;

/// 领取窗口的每个分支各绑定一次全部声明；声明数到上限时语句仍在各后端的绑定参数上限之内。
#[tokio::test]
async fn a_claim_with_the_maximum_declarations_stays_within_the_bind_limit() {
    let fixture = DatabaseFixture::new().await;
    let declarations: Vec<_> = (0..MAX_STORE_DECLARATIONS)
        .map(|index| StoredTaskType {
            kind: 1_000 + index as u64,
            name: format!("bind_limit_{index}"),
            version: 1,
        })
        .collect();
    let task = TaskAdmission {
        task_type: declarations[MAX_STORE_DECLARATIONS - 1].clone(),
        priority: TaskPriority::High,
        ..admission()
    };
    fixture.store.admit(task.clone()).await.unwrap();
    let claimed = fixture
        .store
        .claim(TaskClaim {
            declarations,
            ..claim(1)
        })
        .await
        .unwrap();
    assert_eq!(claimed.len(), 1);
    assert_eq!(claimed[0].admission.id, task.id);
}
