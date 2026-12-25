use super::support::open_sqlite_db;
use kxed_plugins::rollups::{
    APP_WINDOW_KEY, DEFAULT_TABLE_PREFIX, RollupLedgerStore, RollupStore, UtcDay,
};
use std::time::Duration;

#[tokio::test]
async fn ledger_rebuilds_merge_across_callers_and_reset_only_the_matching_day() {
    let db = open_sqlite_db().await;
    let store = RollupStore::new(db.conn.clone(), DEFAULT_TABLE_PREFIX).unwrap();
    let ledger: &dyn RollupLedgerStore = &store;
    let day = UtcDay::from_ymd(2026, 11, 30).unwrap();
    let now = day.start_datetime();
    store.record_schema_changed_at(now).await.unwrap();
    assert_eq!(
        ledger
            .window_row(APP_WINDOW_KEY)
            .await
            .unwrap()
            .unwrap()
            .schema_changed_at,
        Some(now)
    );

    for limit in 1..=4 {
        let table = format!("orders_{limit}");
        let first = day.sub_days(3);
        let midway = day.sub_days(1);
        let later = day.next_day_start_datetime();
        assert!(!store.reset_crash(&table, None, now).await.unwrap());
        assert!(
            ledger
                .schedule_rebuild(&table, 1, day, first, later, now)
                .await
                .is_err()
        );
        assert!(store.window_row(&table).await.unwrap().is_none());
        let mut expected = store
            .schedule_rebuild(&table, 1, midway, day, later, now)
            .await
            .unwrap();
        expected.rebuild_from = Some(first);
        let merged = ledger
            .schedule_rebuild(&table, 2, first, midway, now, now)
            .await
            .unwrap();
        assert_eq!(merged, expected);
        for count in 1..=limit {
            let outcome = store
                .record_day_crash(&table, day, limit, Duration::from_secs(30), now)
                .await
                .unwrap();
            assert_eq!(outcome, (count, count == limit));
        }
        let paused = ledger.window_row(&table).await.unwrap();
        assert!(paused.as_ref().unwrap().paused_until.is_some());
        assert!(!ledger.reset_crash(&table, Some(first), now).await.unwrap());
        assert_eq!(store.window_row(&table).await.unwrap(), paused);
        assert!(store.reset_crash(&table, Some(day), now).await.unwrap());
        assert!(!ledger.reset_crash(&table, None, now).await.unwrap());
        assert_eq!(store.window_row(&table).await.unwrap(), Some(expected));
    }
}
