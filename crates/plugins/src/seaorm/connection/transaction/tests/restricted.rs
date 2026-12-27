use super::{CancellableTransaction, MockMysqlServer};
use std::sync::atomic::Ordering;

#[tokio::test]
async fn tidb_hinted_pool_falls_back_on_1227_restricted_variable_and_caches_downgrade() {
    let server = MockMysqlServer::start("8.0.11-TiDB-v6.0.0", 1).await;
    let db = server.connect_via_config().await;
    server
        .state
        .fail_combined_code
        .store(1227, Ordering::Release);

    let mark1 = server.mark();
    let tx1 = CancellableTransaction::begin_on(&db).await.unwrap();
    assert!(!tx1.can_confirm_after_cancel());
    let selects1 = server.selects_since(mark1);
    assert_eq!(
        selects1.len(),
        2,
        "1227 fallback must run combined once then base without redundant fair_locking read: {selects1:?}"
    );
    assert!(selects1[0].contains("fair_locking"));
    assert!(!selects1[1].contains("fair_locking"));
    tx1.rollback().await.unwrap();

    let mark2 = server.mark();
    let tx2 = CancellableTransaction::begin_on(&db).await.unwrap();
    assert!(!tx2.can_confirm_after_cancel());
    let selects2 = server.selects_since(mark2);
    assert_eq!(
        selects2.len(),
        1,
        "subsequent registration must skip 1227: {selects2:?}"
    );
    assert!(!selects2[0].contains("fair_locking"));
    tx2.rollback().await.unwrap();
    db.close().await.unwrap();
}
