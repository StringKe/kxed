use super::*;
use sea_orm::Database;
use serde_json::json;

#[tokio::test]
async fn sqlite_expired_position_breaks_only_windows_covering_that_sequence() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    SqlPush::migrate(&db).await.unwrap();
    let push = SqlPush::new(db, 10, Duration::from_secs(60));
    let now = 2_000_000_i64;
    for highest in 3..=6_u64 {
        for expired in 2..=highest {
            let topic = format!("room.{highest}.{expired}");
            for n in 1..=highest {
                push.append_at(topic.clone(), "Said".to_owned(), json!({ "n": n }), now)
                    .await
                    .unwrap();
            }
            let healthy = push.replay_at(&topic, 0, None, 10, now + 1).await.unwrap();
            assert!(!healthy.lagged);
            assert!(healthy.events.iter().map(|event| event.seq).eq(1..=highest));

            let stored = push.scoped_topic(&topic);
            let sql = format!(
                "UPDATE {} SET expires_at = ? WHERE topic = ? AND seq = ?",
                push.tables().events
            );
            let update = push
                .database
                .execute_raw(bind_statement(
                    DbBackend::Sqlite,
                    &sql,
                    vec![(now - 1).into(), stored.into(), (expired as i64).into()],
                ))
                .await
                .unwrap();
            assert_eq!(update.rows_affected(), 1);
            for after in 0..=highest {
                let replay = push
                    .replay_at(&topic, after, None, 10, now + 1)
                    .await
                    .unwrap();
                let expected: Vec<_> = if after < expired {
                    Vec::new()
                } else {
                    (after + 1..=highest).collect()
                };
                let actual: Vec<_> = replay.events.iter().map(|event| event.seq).collect();
                assert_eq!(
                    (actual, replay.lagged),
                    (expected, after < expired),
                    "highest={highest} expired={expired} after={after}"
                );
            }
        }
    }
}
