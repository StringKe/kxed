//! `notify dead retry` / `notify dead purge` 的 `--dry-run` 只读预览：零写库，统计将重投或将删除的死信数量。

use super::MAX_ROWS;
use crate::notify::store::{NotifyStore, MAX_PURGE_IDS, MAX_REPLAY_ROWS};
use crate::notify::NotifyError;
use kxed_core::command::{Cell, Output, Record};
use kxed_core::AppErr;
use std::collections::BTreeSet;

pub(super) async fn preview_retry(
    store: &NotifyStore,
    ids: &[u64],
    all: bool,
    channel: Option<&str>,
    after: Option<u64>,
) -> Result<Output, AppErr> {
    let (would_retry, next) = if all {
        count_all(store, channel, after, MAX_REPLAY_ROWS).await?
    } else {
        (count_ids(store, ids).await?, None)
    };
    let mut record = Record::new()
        .field("dry_run", true)
        .field("would_retry", would_retry)
        .field("next", Cell::opt(next))
        .note("dry-run: no notification dead letters were requeued");
    if next.is_some() {
        record = record.note(format!(
            "stopped after {MAX_REPLAY_ROWS} dead letters; pass next to --all --after to continue"
        ));
    }
    Ok(record.into())
}

pub(super) async fn preview_purge(
    store: &NotifyStore,
    ids: &[u64],
    all: bool,
    channel: Option<&str>,
) -> Result<Output, AppErr> {
    let (would_purge, more) = if all {
        let (count, next) = count_all(store, channel, None, MAX_ROWS).await?;
        (count, next.is_some())
    } else {
        (count_ids(store, ids).await?, false)
    };
    let mut record = Record::new()
        .field("dry_run", true)
        .field("would_purge", would_purge)
        .field("more", more)
        .note("dry-run: no notification dead letters were purged");
    if more {
        record = record.note(format!(
            "stopped after {MAX_ROWS} dead letters; run the same command again to purge the rest"
        ));
    }
    Ok(record.into())
}

async fn count_all(
    store: &NotifyStore,
    channel: Option<&str>,
    mut after: Option<u64>,
    max_rows: u64,
) -> Result<(u64, Option<u64>), NotifyError> {
    let mut count = 0_u64;
    let page_size = MAX_PURGE_IDS as u64;
    while count < max_rows {
        let wanted = page_size.min(max_rows - count);
        let letters = store.dead_letters(channel, after, wanted).await?;
        let fetched = letters.len() as u64;
        count += fetched;
        after = letters.last().map(|letter| letter.id);
        if fetched < wanted {
            return Ok((count, None));
        }
    }
    let more = !store.dead_letters(channel, after, 1).await?.is_empty();
    Ok((count, more.then_some(after).flatten()))
}

async fn count_ids(store: &NotifyStore, ids: &[u64]) -> Result<u64, NotifyError> {
    let wanted: BTreeSet<u64> = ids.iter().copied().collect();
    let (Some(&min_id), Some(&max_id)) = (wanted.first(), wanted.last()) else {
        return Ok(0);
    };
    let mut cursor = min_id.checked_sub(1);
    let mut matched = 0_u64;
    let page_size = MAX_PURGE_IDS as u64;
    loop {
        let letters = store.dead_letters(None, cursor, page_size).await?;
        if letters.is_empty() {
            return Ok(matched);
        }
        for letter in &letters {
            if letter.id > max_id {
                return Ok(matched);
            }
            if wanted.contains(&letter.id) {
                matched += 1;
            }
        }
        cursor = letters.last().map(|letter| letter.id);
        if (letters.len() as u64) < page_size {
            return Ok(matched);
        }
    }
}

#[cfg(all(test, feature = "seaorm-sqlite"))]
mod tests {
    use super::{preview_purge, preview_retry};
    use crate::notify::store::schema::create_statements;
    use crate::notify::store::{NotifyStore, NotifyTables, DEAD_LETTER_TABLE};
    use crate::seaorm::sea_orm::{ConnectOptions, ConnectionTrait, Database};
    use crate::seaorm::SqlDialect;
    use kxed_core::command::Output;
    use serde_json::json;
    use std::sync::Arc;

    fn assert_dry_run_note(output: &Output) {
        let notes = match output.body() {
            Output::Record(record) => record.notes(),
            other => panic!("expected record, got {other:?}"),
        };
        assert!(
            notes.iter().any(|note| note.starts_with("dry-run:")),
            "missing dry-run note in {notes:?}"
        );
    }

    async fn seeded_store() -> NotifyStore {
        let mut options = ConnectOptions::new("sqlite::memory:");
        options.max_connections(1);
        let db = Arc::new(Database::connect(options).await.unwrap());
        let tables = NotifyTables::default();
        for sql in create_statements(SqlDialect::Sqlite, &tables) {
            db.execute_unprepared(&sql).await.unwrap();
        }
        for (id, channel) in [(10_i64, "email"), (20, "email"), (30, "sms")] {
            let sql = format!(
                "INSERT INTO {DEAD_LETTER_TABLE} \
                 (id, outbox_id, notification_id, channel, recipient_kind, recipient_id, name, body, reason, attempts, failed_at) \
                 VALUES ({id}, {id}, 'n-{id}', '{channel}', 'user', 'u1', 'alert', '{{}}', 'timeout', 3, 1000)"
            );
            db.execute_unprepared(&sql).await.unwrap();
        }
        NotifyStore::new(db)
    }

    #[tokio::test]
    async fn notify_dead_retry_and_purge_dry_run_preview_without_mutating_sqlite() {
        let store = seeded_store().await;

        let retry_all = preview_retry(&store, &[], true, Some("email"), None)
            .await
            .unwrap();
        assert_eq!(retry_all.to_json()["dry_run"], json!(true));
        assert_eq!(retry_all.to_json()["would_retry"], json!(2));
        assert_eq!(retry_all.to_json()["next"], serde_json::Value::Null);
        assert_dry_run_note(&retry_all);

        let retry_ids = preview_retry(&store, &[10, 30, 999, 10], false, None, None)
            .await
            .unwrap();
        assert_eq!(retry_ids.to_json()["dry_run"], json!(true));
        assert_eq!(retry_ids.to_json()["would_retry"], json!(2));
        assert_dry_run_note(&retry_ids);

        let purge_all = preview_purge(&store, &[], true, None).await.unwrap();
        assert_eq!(purge_all.to_json()["dry_run"], json!(true));
        assert_eq!(purge_all.to_json()["would_purge"], json!(3));
        assert_eq!(purge_all.to_json()["more"], json!(false));
        assert_dry_run_note(&purge_all);

        let purge_ids = preview_purge(&store, &[20, 404], false, None)
            .await
            .unwrap();
        assert_eq!(purge_ids.to_json()["would_purge"], json!(1));
        assert_dry_run_note(&purge_ids);

        // Storage must remain untouched: still 3 dead letters and 0 pending outbox rows.
        assert_eq!(store.dead_letters(None, None, 10).await.unwrap().len(), 3);
        let status = store.status().await.unwrap();
        assert!(status.iter().all(|ch| ch.pending == 0));
    }
}
