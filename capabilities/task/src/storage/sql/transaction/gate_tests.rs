use super::super::{SqlTaskStore, SqlTaskStoreConfig};
use crate::storage::TaskStore;
use crate::TaskId;
use std::sync::Arc;
use std::task::Poll;
use std::time::Duration;
use tokio::sync::Semaphore;

async fn gated_store() -> (SqlTaskStore, Arc<Semaphore>) {
    let config = SqlTaskStoreConfig {
        url: "sqlite::memory:".to_owned().into(),
        ..SqlTaskStoreConfig::default()
    };
    let mut store = SqlTaskStore::connect(&config).await.unwrap();
    let gate = Arc::new(Semaphore::new(1));
    store.control_gate = Some(gate.clone());
    store.gate_background = true;
    (store, gate)
}

async fn returned(gate: &Semaphore) -> bool {
    let wait = async {
        while gate.available_permits() == 0 {
            tokio::task::yield_now().await;
        }
    };
    tokio::time::timeout(Duration::from_secs(2), wait)
        .await
        .is_ok()
}

/// 放弃的读事务要等回滚在数据库上结束才交还许可，否则重发的读再占一条连接。
#[tokio::test]
async fn an_abandoned_read_transaction_keeps_its_permit_until_rolled_back() {
    let (store, gate) = gated_store().await;
    let transaction = store.begin_read().await.unwrap();
    assert_eq!(gate.available_permits(), 0);
    drop(transaction);
    assert_eq!(
        gate.available_permits(),
        0,
        "the permit must stay with the rollback of the abandoned transaction"
    );
    assert!(returned(&gate).await);
    store.close().await.unwrap();
}

/// 经闸门的读在查询途中被放弃，许可留在独立任务里，到查询结束才交还。
#[tokio::test]
async fn an_abandoned_gated_read_keeps_its_permit_until_the_query_ends() {
    let (store, gate) = gated_store().await;
    let mut get = store.get(TaskId::from_bytes([9; 16]));
    std::future::poll_fn(|context| {
        assert!(get.as_mut().poll(context).is_pending());
        Poll::Ready(())
    })
    .await;
    assert_eq!(gate.available_permits(), 0);
    drop(get);
    assert_eq!(
        gate.available_permits(),
        0,
        "the permit must stay with the query the caller abandoned"
    );
    assert!(returned(&gate).await);
    store.close().await.unwrap();
}
