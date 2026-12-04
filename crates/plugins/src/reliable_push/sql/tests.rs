use super::*;
use crate::seaorm::SqlDialect;
use sea_orm::Database;
use serde_json::json;

async fn sqlite_push(retention: usize, ttl: Duration) -> SqlPush {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    SqlPush::migrate(&db).await.unwrap();
    SqlPush::migrate(&db).await.unwrap();
    SqlPush::new(db, retention, ttl)
}

#[tokio::test]
async fn sqlite_append_replay_retention_ttl_and_reset_protection() {
    let push = sqlite_push(3, Duration::from_secs(10)).await;
    let t0 = 1_000_000_i64;

    // 未知 topic：after == 0 返回空且不 lagged；after > 0 返回 lagged。
    assert_eq!(
        push.replay_at("room.1", 0, 10, t0).await.unwrap(),
        Replay::default()
    );
    assert_eq!(
        push.replay_at("room.1", 1, 10, t0).await.unwrap(),
        Replay {
            events: Vec::new(),
            lagged: true,
        }
    );

    // 写入 5 条（retention = 3），seq 严格递增且裁剪至 [3, 4, 5]。
    for n in 1..=5_u64 {
        let seq = push
            .append_at(
                "room.1".to_owned(),
                "Said".to_owned(),
                json!({ "n": n }),
                t0 + (n as i64) * 1_000,
            )
            .await
            .unwrap();
        assert_eq!(seq, n);
    }
    assert_eq!(
        push.append_at("room.2".to_owned(), "Said".to_owned(), json!({}), t0)
            .await
            .unwrap(),
        1,
        "independent sequence per topic"
    );

    // 顺序追平（after = 2，保留窗口 [3, 4, 5] 无缺口）。
    let caught_up = push.replay_at("room.1", 2, 10, t0 + 6_000).await.unwrap();
    assert!(!caught_up.lagged);
    assert_eq!(
        caught_up.events.iter().map(|e| e.seq).collect::<Vec<_>>(),
        vec![3, 4, 5]
    );

    // retention 挤出（after = 0，缺少 1、2）。
    let trimmed = push.replay_at("room.1", 0, 10, t0 + 6_000).await.unwrap();
    assert!(trimmed.lagged);
    assert_eq!(
        trimmed.events.iter().map(|e| e.seq).collect::<Vec<_>>(),
        vec![3, 4, 5]
    );

    // limit 截断报 lagged。
    let partial = push.replay_at("room.1", 2, 2, t0 + 6_000).await.unwrap();
    assert!(partial.lagged);
    assert_eq!(
        partial.events.iter().map(|e| e.seq).collect::<Vec<_>>(),
        vec![3, 4]
    );

    // resume_from == latest 返回空且不 lagged。
    assert_eq!(
        push.replay_at("room.1", 5, 10, t0 + 6_000).await.unwrap(),
        Replay::default()
    );

    // resume_from > latest 触发重置保护报 lagged。
    for cursor in [6_u64, 99, u64::MAX] {
        let past = push
            .replay_at("room.1", cursor, 10, t0 + 6_000)
            .await
            .unwrap();
        assert!(past.lagged, "cursor {cursor} > latest 5 must lag");
        assert!(past.events.is_empty());
    }

    // 部分 TTL 过期（seq 3 于 t0+13_000 过期，seq 4/5 仍有效）。
    let mid = t0 + 13_500;
    let mid_from_two = push.replay_at("room.1", 2, 10, mid).await.unwrap();
    assert!(mid_from_two.lagged, "seq 3 expired");
    assert_eq!(
        mid_from_two
            .events
            .iter()
            .map(|e| e.seq)
            .collect::<Vec<_>>(),
        vec![4, 5]
    );
    let mid_from_three = push.replay_at("room.1", 3, 10, mid).await.unwrap();
    assert!(!mid_from_three.lagged);
    assert_eq!(
        mid_from_three
            .events
            .iter()
            .map(|e| e.seq)
            .collect::<Vec<_>>(),
        vec![4, 5]
    );

    // 全部过期：after < latest 报 lagged 且不返回陈旧事件；after == latest 不报 lagged。
    let after_all = t0 + 20_000;
    let stale = push.replay_at("room.1", 0, 10, after_all).await.unwrap();
    assert!(stale.lagged);
    assert!(stale.events.is_empty());
    assert_eq!(
        push.replay_at("room.1", 5, 10, after_all).await.unwrap(),
        Replay::default()
    );
}

#[test]
fn ddl_statements_cover_all_four_sql_dialects() {
    for dialect in [
        SqlDialect::Sqlite,
        SqlDialect::Postgres,
        SqlDialect::MySql,
        SqlDialect::TiDb,
    ] {
        let statements = schema::create_statements(dialect);
        assert!(statements.iter().any(|sql| sql.contains(TOPICS_TABLE)));
        assert!(statements.iter().any(|sql| sql.contains(EVENTS_TABLE)));
    }
    assert_eq!(reliable_push_migrations().len(), 1);
}
