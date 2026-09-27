use super::{
    options, until, DatabaseFixture, FaultStore, Host, InstanceTrigger, Probe, TaskOutcome,
};
use crate::service_support::{settings, settled};
use std::sync::Arc;
use std::time::Duration;

/// 其他实例完成的任务收不到本机完成提示；同一实例的多个结果等待者共用一次存储读取，而不是各自按间隔读取。
#[tokio::test]
async fn result_waiters_on_one_instance_share_one_storage_poll() {
    let fixture = DatabaseFixture::new().await;
    let executor = Host::new(Arc::new(fixture.store.clone()), 1).await;
    let task = executor
        .service
        .submit(
            Probe {
                wait: true,
                failures: 0,
            },
            InstanceTrigger::Now,
            options(),
        )
        .await
        .unwrap();
    until(|| executor.state.attempts.lock().unwrap().len() == 1).await;
    let store = FaultStore::new(fixture.reconnect().await);
    let mut config = settings();
    config.storage_poll_interval = Duration::from_millis(50);
    let observer = Host::with_settings(store.clone(), 2, config).await;
    let mut waiters = Vec::new();
    for _ in 0..8 {
        let handle = observer.service.lookup::<Probe>(task.id()).await.unwrap();
        waiters.push(tokio::spawn(async move { settled(&handle).await }));
    }
    let inspections = || {
        store
            .inspections
            .lock()
            .unwrap()
            .get(&task.id())
            .copied()
            .unwrap_or(0)
    };
    until(|| inspections() >= 8).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let before = inspections();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let polled = inspections() - before;
    assert!(
        polled <= 16,
        "8 个等待者在 10 个轮询间隔内读取 {polled} 次，没有合并为每间隔一次"
    );
    executor.state.gate.add_permits(1);
    for waiter in waiters {
        let result = tokio::time::timeout(Duration::from_secs(2), waiter)
            .await
            .expect("跨实例完成在轮询间隔内被发现")
            .unwrap()
            .unwrap();
        assert_eq!(result.as_ref(), &TaskOutcome::Succeeded((1, 0)));
    }
    observer.service.shutdown().await.unwrap();
    executor.service.shutdown().await.unwrap();
}
