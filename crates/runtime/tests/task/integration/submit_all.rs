use crate::support::EchoTask;
use kxed_core::testing::EVENT_LIMIT;
use kxed_runtime::task::{TaskOutcome, TaskService, TaskSettings, TaskSubmitError};

/// 显式内存模式逐条接纳：handle 与输入同序，各自执行完；超过 1000 条整批拒绝。
#[tokio::test]
async fn submit_all_in_memory_admits_each_task_in_order() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let batch = (0..3_u8).map(|byte| EchoTask(vec![byte]));
    let handles = service.submit_all(batch).await.unwrap();
    for (byte, handle) in (0..3_u8).zip(&handles) {
        let outcome = tokio::time::timeout(EVENT_LIMIT, handle.outcome())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded(vec![byte]));
    }
    let refused = service
        .submit_all((0..1_001).map(|_| EchoTask(Vec::new())))
        .await;
    assert!(matches!(refused, Err(TaskSubmitError::TooLarge)));
    service.shutdown().await.unwrap();
}
