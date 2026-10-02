use super::super::gate::ControlGate;
use super::super::{SqlTaskStore, SqlTaskStoreConfig};
use crate::storage::TaskStore;
use crate::TaskId;
use std::sync::Arc;
use std::task::Poll;
use std::time::Duration;
use tokio::sync::Semaphore;

fn memory() -> SqlTaskStoreConfig {
    SqlTaskStoreConfig {
        url: "sqlite::memory:".to_owned().into(),
        ..SqlTaskStoreConfig::default()
    }
}

async fn gated_store() -> (SqlTaskStore, Arc<Semaphore>) {
    let mut store = SqlTaskStore::connect(&memory()).await.unwrap();
    let gate = ControlGate::new(1);
    let shared = gate.shared.clone();
    store.control_gate = Some(gate);
    store.gate_background = true;
    (store, shared)
}

/// 后台读占满它能取到的许可时，前台 inspect 仍有 1 个许可，在 `control_deadline` 内返回。
#[tokio::test]
async fn saturated_background_reads_leave_a_permit_for_control_reads() {
    let store = SqlTaskStore::connect(&memory()).await.unwrap();
    let mut readers = Vec::new();
    while let Ok(begun) = tokio::time::timeout(Duration::from_millis(100), store.begin_read()).await
    {
        readers.push(begun.unwrap());
    }
    assert!(!readers.is_empty());
    let inspect = store.inspect(TaskId::from_bytes([10; 16]));
    let inspected = tokio::time::timeout(Duration::from_secs(1), inspect)
        .await
        .expect("control read waited behind background reads");
    assert!(inspected.unwrap().is_none());
    drop(readers);
    store.close().await.unwrap();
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
