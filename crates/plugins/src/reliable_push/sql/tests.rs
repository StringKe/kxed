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
        push.replay_at("room.1", 0, None, 10, t0).await.unwrap(),
        Replay::default()
    );
    assert_eq!(
        push.replay_at("room.1", 1, None, 10, t0).await.unwrap(),
        Replay {
            events: Vec::new(),
            lagged: true,
            epoch: None,
        }
    );

    // 写入 5 条（retention = 3），seq 严格递增且裁剪至 [3, 4, 5]。
    let mut room1_epoch = None;
    for n in 1..=5_u64 {
        let (seq, epoch) = push
            .append_at(
                "room.1".to_owned(),
                "Said".to_owned(),
                json!({ "n": n }),
                t0 + (n as i64) * 1_000,
            )
            .await
            .unwrap();
        assert_eq!(seq, n);
        if let Some(prev) = &room1_epoch {
            assert_eq!(prev, &epoch);
        } else {
            room1_epoch = Some(epoch);
        }
    }
    let room1_epoch = room1_epoch.unwrap();
    assert_eq!(
        push.append_at("room.2".to_owned(), "Said".to_owned(), json!({}), t0)
            .await
            .unwrap()
            .0,
        1,
        "independent sequence per topic"
    );

    // 顺序追平（after = 2，保留窗口 [3, 4, 5] 无缺口）。
    let caught_up = push
        .replay_at("room.1", 2, Some(&room1_epoch), 10, t0 + 6_000)
        .await
        .unwrap();
    assert!(!caught_up.lagged);
    assert_eq!(caught_up.epoch.as_deref(), Some(room1_epoch.as_str()));
    assert_eq!(
        caught_up.events.iter().map(|e| e.seq).collect::<Vec<_>>(),
        vec![3, 4, 5]
    );

    // retention 挤出（after = 0，缺少 1、2）：严格连续性校验返回空列表且 lagged=true。
    let trimmed = push
        .replay_at("room.1", 0, Some(&room1_epoch), 10, t0 + 6_000)
        .await
        .unwrap();
    assert!(trimmed.lagged);
    assert!(trimmed.events.is_empty());

    // limit 截断报 lagged（前 limit 条严格连续）。
    let partial = push
        .replay_at("room.1", 2, Some(&room1_epoch), 2, t0 + 6_000)
        .await
        .unwrap();
    assert!(partial.lagged);
    assert_eq!(
        partial.events.iter().map(|e| e.seq).collect::<Vec<_>>(),
        vec![3, 4]
    );

    // resume_from == latest 返回空且不 lagged。
    let at_head = push
        .replay_at("room.1", 5, Some(&room1_epoch), 10, t0 + 6_000)
        .await
        .unwrap();
    assert!(!at_head.lagged);
    assert!(at_head.events.is_empty());
    assert_eq!(at_head.epoch.as_deref(), Some(room1_epoch.as_str()));

    // resume_from > latest 触发重置保护报 lagged。
    for cursor in [6_u64, 99, u64::MAX] {
        let past = push
            .replay_at("room.1", cursor, None, 10, t0 + 6_000)
            .await
            .unwrap();
        assert!(past.lagged, "cursor {cursor} > latest 5 must lag");
        assert!(past.events.is_empty());
    }

    // 部分 TTL 过期（seq 3 于 t0+13_000 过期，seq 4/5 仍有效）。
    let mid = t0 + 13_500;
    let mid_from_two = push.replay_at("room.1", 2, None, 10, mid).await.unwrap();
    assert!(mid_from_two.lagged, "seq 3 expired");
    assert!(mid_from_two.events.is_empty());
    let mid_from_three = push.replay_at("room.1", 3, None, 10, mid).await.unwrap();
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
    let stale = push
        .replay_at("room.1", 0, None, 10, after_all)
        .await
        .unwrap();
    assert!(stale.lagged);
    assert!(stale.events.is_empty());
    let head_after_all = push
        .replay_at("room.1", 5, Some(&room1_epoch), 10, after_all)
        .await
        .unwrap();
    assert!(!head_after_all.lagged);
    assert!(head_after_all.events.is_empty());
}

#[tokio::test]
async fn sqlite_isolates_topics_by_app_namespace_and_shares_across_replicas() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("shared.sqlite");
    let url = format!("sqlite://{}?mode=rwc", db_path.display());

    let db_a = Database::connect(&url).await.unwrap();
    SqlPush::migrate(&db_a).await.unwrap();
    let app_a = SqlPush::new(db_a.clone(), 16, Duration::from_secs(60)).with_namespace("audit_a");
    let (a1, _) = app_a
        .append_at(
            "orders.1".to_owned(),
            "Updated".to_owned(),
            json!({"a": 1}),
            1000,
        )
        .await
        .unwrap();
    let (a2, epoch_a) = app_a
        .append_at(
            "orders.1".to_owned(),
            "Updated".to_owned(),
            json!({"a": 2}),
            1001,
        )
        .await
        .unwrap();
    assert_eq!((a1, a2), (1, 2));

    // 同库不同 app.slug 完全隔离：B 读不到 A 的记录，且独立从 seq=1 计数。
    let db_b = Database::connect(&url).await.unwrap();
    let app_b = SqlPush::new(db_b, 16, Duration::from_secs(60)).with_namespace("audit_b");
    let replay_b_empty = app_b
        .replay_at("orders.1", 0, None, 10, 1002)
        .await
        .unwrap();
    assert!(!replay_b_empty.lagged);
    assert!(replay_b_empty.events.is_empty());
    let (b1, epoch_b) = app_b
        .append_at(
            "orders.1".to_owned(),
            "Updated".to_owned(),
            json!({"b": 1}),
            1003,
        )
        .await
        .unwrap();
    assert_eq!(b1, 1);
    assert_ne!(epoch_a, epoch_b);

    // 同应用多副本（相同 app.slug）共享同一命名空间与序号。
    let replica_a = SqlPush::new(db_a, 16, Duration::from_secs(60)).with_namespace("audit_a");
    let replay_a = replica_a
        .replay_at("orders.1", 0, Some(&epoch_a), 10, 1004)
        .await
        .unwrap();
    assert!(!replay_a.lagged);
    assert_eq!(
        replay_a.events.iter().map(|e| e.seq).collect::<Vec<_>>(),
        vec![1, 2]
    );
}

#[tokio::test]
async fn sqlite_single_expired_event_in_middle_reports_lagged_without_skipping() {
    let push = sqlite_push(10, Duration::from_secs(60)).await;
    let t0 = 2_000_000_i64;
    for n in 1..=3_u64 {
        push.append_at(
            "room.gap".to_owned(),
            "Said".to_owned(),
            json!({ "n": n }),
            t0 + n as i64,
        )
        .await
        .unwrap();
    }

    // 正常回放 after = 1 得到 [2, 3]。
    let healthy = push
        .replay_at("room.gap", 1, None, 10, t0 + 100)
        .await
        .unwrap();
    assert!(!healthy.lagged);
    assert_eq!(
        healthy.events.iter().map(|e| e.seq).collect::<Vec<_>>(),
        vec![2, 3]
    );

    // 手动将序号 2 设为过期：绝不能静默跳号返回 [3]，必须立即返回 events=[] 且 lagged=true。
    let storage_topic = push.scoped_topic("room.gap");
    let expire_sql =
        format!("UPDATE {EVENTS_TABLE} SET expires_at = ? WHERE topic = ? AND seq = 2");
    push.database
        .execute_raw(bind_statement(
            DbBackend::Sqlite,
            &expire_sql,
            vec![(t0 - 1).into(), storage_topic.into()],
        ))
        .await
        .unwrap();

    let gapped = push
        .replay_at("room.gap", 1, None, 10, t0 + 100)
        .await
        .unwrap();
    assert!(gapped.lagged, "missing seq 2 must report lagged");
    assert!(gapped.events.is_empty(), "must not return partial [3]");
}

#[tokio::test]
async fn sqlite_epoch_change_after_clear_and_legacy_table_upgrade() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    // 模拟旧版无 epoch 列的表，验证 migrate 自动补列。
    db.execute_unprepared(&format!(
        "CREATE TABLE {TOPICS_TABLE} (topic TEXT NOT NULL PRIMARY KEY, latest_seq BIGINT NOT NULL DEFAULT 0, updated_at BIGINT NOT NULL)"
    ))
    .await
    .unwrap();
    SqlPush::migrate(&db).await.unwrap();

    let push = SqlPush::new(db.clone(), 10, Duration::from_secs(60)).with_namespace("app");
    let (_, epoch1) = push
        .append_at("room.1".to_owned(), "Ev".to_owned(), json!({"n": 1}), 1000)
        .await
        .unwrap();
    push.append_at("room.1".to_owned(), "Ev".to_owned(), json!({"n": 2}), 1001)
        .await
        .unwrap();

    // 清表重建主题并重新写入 1、2（产生 epoch2）。
    db.execute_unprepared(&format!("DELETE FROM {EVENTS_TABLE}"))
        .await
        .unwrap();
    db.execute_unprepared(&format!("DELETE FROM {TOPICS_TABLE}"))
        .await
        .unwrap();
    let (_, epoch2) = push
        .append_at("room.1".to_owned(), "Ev".to_owned(), json!({"n": 1}), 2000)
        .await
        .unwrap();
    push.append_at("room.1".to_owned(), "Ev".to_owned(), json!({"n": 2}), 2001)
        .await
        .unwrap();
    assert_ne!(epoch1, epoch2);

    // 带旧 (epoch1, 2) 重连必须报 lagged=true，即使新主题已追平到 latest=2。
    let stale = push
        .replay_at("room.1", 2, Some(&epoch1), 10, 2002)
        .await
        .unwrap();
    assert!(stale.lagged);
    assert!(stale.events.is_empty());

    // 带新 (epoch2, 1) 重连正常返回 [2]。
    let ok = push
        .replay_at("room.1", 1, Some(&epoch2), 10, 2002)
        .await
        .unwrap();
    assert!(!ok.lagged);
    assert_eq!(ok.events.iter().map(|e| e.seq).collect::<Vec<_>>(), vec![2]);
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
