use super::super::super::gate::ControlGate;
use super::super::super::{SqlTaskStore, SqlTaskStoreConfig};
use super::admission;
use crate::task::TaskId;
use crate::task::storage::{TaskStore, TaskStoreError};
use bytes::Bytes;
use kxed_core::audit::Actor;
use sea_orm::sea_query::Query;
use sea_orm::{ConnectionTrait, TransactionTrait};
use std::future::Future;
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

/// 后台读占满它能取到的许可时，前台 inspect 仍有 1 个许可，在 `control_timeout` 内返回。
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
    let inspected = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, inspect)
        .await
        .expect("control read waited behind background reads");
    assert!(matches!(
        inspected,
        Ok(crate::task::storage::Inspection::Absent)
    ));
    drop(readers);
    store.close().await.unwrap();
}

async fn returned(gate: &Semaphore) -> bool {
    let wait = async {
        while gate.available_permits() == 0 {
            tokio::task::yield_now().await;
        }
    };
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, wait)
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

/// 外部写锁阻塞取消的 `BEGIN IMMEDIATE` 至超时后，调用方收到确定未写入的 `Overloaded`，许可随排队中的 `BEGIN` 在锁释放回滚后归还且记录保持未取消。
#[tokio::test]
async fn an_abandoned_cancel_keeps_its_permit_until_its_begin_ends() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("tasks.sqlite");
    let config = SqlTaskStoreConfig {
        url: format!("sqlite://{}?mode=rwc", path.display()).into(),
        ..SqlTaskStoreConfig::default()
    };
    let mut store = SqlTaskStore::connect(&config).await.unwrap();
    let control = ControlGate::new(1);
    let gate = control.shared.clone();
    store.control_gate = Some(control);
    let id = store.admit(admission(b"cancel")).await.unwrap();
    let lock = store.database.begin().await.unwrap();
    let statement = Query::update()
        .table(store.records_table())
        .value("input", b"locked".to_vec())
        .cond_where(store.by_id(id))
        .to_owned();
    lock.execute(&statement).await.unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_millis(300);
    let retention = Duration::from_secs(60);
    let cancel = store.cancel_by(id, Bytes::new(), retention, Actor::system(), deadline);
    assert_eq!(cancel.await, Err(TaskStoreError::Overloaded));
    assert_eq!(
        gate.available_permits(),
        0,
        "the permit must stay with the BEGIN the caller abandoned"
    );
    lock.rollback().await.unwrap();
    assert!(returned(&gate).await);
    let snapshot = store.inspect(id).await.unwrap().found().unwrap();
    assert!(
        snapshot.status != crate::task::TaskStatus::Cancelled,
        "a cancel abandoned before its transaction began writes nothing"
    );
    store.close().await.unwrap();
}

#[tokio::test]
async fn result_polling_keeps_the_foreground_permit_available() {
    for max_connections in [4, 6, 8] {
        let config = memory().with_max_connections(max_connections);
        let store = SqlTaskStore::connect(&config).await.unwrap();
        let gate = store.control_gate.as_ref().unwrap();
        let mut held = Vec::new();
        while let Some(permit) = gate.try_background() {
            held.push(permit);
        }
        let id = TaskId::from_bytes([10; 16]);
        let mut polling = store.settled_among(vec![id]);
        let mut control = std::pin::pin!(gate.foreground());
        std::future::poll_fn(|cx| {
            assert!(polling.as_mut().poll(cx).is_pending());
            assert!(control.as_mut().poll(cx).is_ready());
            Poll::Ready(())
        })
        .await;
        assert!(matches!(
            store.inspect(id).await.unwrap(),
            crate::task::storage::Inspection::Absent
        ));
        drop(held);
        assert_eq!(polling.await.unwrap(), [id]);
        store.close().await.unwrap();
    }
}

#[tokio::test]
async fn a_single_connection_queues_result_polling_only_at_the_pool() {
    let store = SqlTaskStore::connect(&memory().with_max_connections(1))
        .await
        .unwrap();
    let permit = store.control_permit().await.unwrap();
    let id = TaskId::from_bytes([11; 16]);
    let pending = store.settled_among(vec![id]);
    assert_eq!(
        tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, pending)
            .await
            .unwrap()
            .unwrap(),
        [id]
    );
    drop(permit);
    store.close().await.unwrap();
}
