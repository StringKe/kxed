//! `search dead retry` / `search relay run` / `search outbox purge` 的 `--dry-run` 只读预览：零写库、不领取租约、不调用搜索引擎写入。

use crate::search::SearchError;
use crate::search::sync::{MAX_REPLAY_ROWS, SyncRelay, backlogs_within};
use kxed_core::AppErr;
use kxed_core::command::{Cell, Output, Record};
use std::collections::BTreeSet;

const PAGE_SIZE: u64 = 512;

pub(super) async fn preview_dead_retry(
    relay: &SyncRelay,
    index: String,
    ids: &[u64],
    all: bool,
    after: Option<u64>,
) -> Result<Output, AppErr> {
    let (would_retry, next) = if all {
        count_all_dead(relay, &index, after, MAX_REPLAY_ROWS).await?
    } else {
        (count_dead_ids(relay, &index, ids).await?, None)
    };
    let mut record = Record::new()
        .field("dry_run", true)
        .field("index", index)
        .field("would_retry", would_retry)
        .field("next", Cell::opt(next))
        .note("dry-run: no search dead letters were requeued");
    if next.is_some() {
        record = record.note(format!(
            "stopped after {MAX_REPLAY_ROWS} dead letters; pass next to --all --after to continue"
        ));
    }
    Ok(record.into())
}

pub(super) async fn preview_relay_run(relay: &SyncRelay) -> Result<Output, AppErr> {
    let mut indexes = 0_u64;
    let mut indexes_with_pending = 0_u64;
    let mut would_process = 0_u64;
    let mut dead_letters = 0_u64;
    for index in relay.indexes() {
        indexes += 1;
        let status = relay.search().sync_status(index).await?;
        if status.pending > 0 {
            indexes_with_pending += 1;
        }
        would_process += status.pending;
        dead_letters += status.dead_letters;
    }
    Ok(Record::new()
        .field("dry_run", true)
        .field("would_process", would_process)
        .field("indexes", indexes)
        .field("indexes_with_pending", indexes_with_pending)
        .field("dead_letters", dead_letters)
        .note("dry-run: no outbox rows were claimed or synced")
        .into())
}

pub(super) async fn preview_outbox_purge(
    relay: &SyncRelay,
    index: String,
) -> Result<Output, AppErr> {
    let tables = relay.store().sql_tables().ok_or_else(|| {
        SearchError::unsupported("custom SearchSyncStore does not support SQL outbox purge")
    })?;
    let named = backlogs_within(&**relay.search().database(), tables).await?;
    let (would_purge_outbox, would_purge_dead_letters) = named
        .into_iter()
        .find(|(name, _)| name == &index)
        .map_or((0, 0), |(_, backlog)| {
            (backlog.pending, backlog.dead_letters)
        });
    Ok(Record::new()
        .field("dry_run", true)
        .field("index", index)
        .field("would_purge_outbox", would_purge_outbox)
        .field("would_purge_dead_letters", would_purge_dead_letters)
        .note("dry-run: no outbox rows or dead letters were deleted")
        .into())
}

async fn count_all_dead(
    relay: &SyncRelay,
    index: &str,
    mut after: Option<u64>,
    max_rows: u64,
) -> Result<(u64, Option<u64>), SearchError> {
    let search = relay.search();
    let mut count = 0_u64;
    while count < max_rows {
        let wanted = PAGE_SIZE.min(max_rows - count);
        let letters = search.dead_letters(index, after, wanted).await?;
        let fetched = letters.len() as u64;
        count += fetched;
        after = letters.last().map(|letter| letter.id);
        if fetched < wanted {
            return Ok((count, None));
        }
    }
    let more = !search.dead_letters(index, after, 1).await?.is_empty();
    Ok((count, more.then_some(after).flatten()))
}

async fn count_dead_ids(relay: &SyncRelay, index: &str, ids: &[u64]) -> Result<u64, SearchError> {
    let wanted: BTreeSet<u64> = ids.iter().copied().collect();
    let (Some(&min_id), Some(&max_id)) = (wanted.first(), wanted.last()) else {
        return Ok(0);
    };
    let search = relay.search();
    let mut cursor = min_id.checked_sub(1);
    let mut matched = 0_u64;
    loop {
        let letters = search.dead_letters(index, cursor, PAGE_SIZE).await?;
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
        if (letters.len() as u64) < PAGE_SIZE {
            return Ok(matched);
        }
    }
}

#[cfg(all(test, feature = "seaorm-sqlite"))]
mod tests {
    use super::{preview_dead_retry, preview_outbox_purge, preview_relay_run};
    use crate::seaorm::sea_orm::{ConnectOptions, ConnectionTrait, Database};
    use crate::search::sync::{self, SyncRegistry, SyncRelay, backlogs};
    use crate::search::{ConfiguredSearchEngine, MemoryEngine, Search};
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

    #[tokio::test]
    async fn search_dead_retry_relay_run_and_outbox_purge_dry_run_do_not_mutate_sqlite() {
        let mut options = ConnectOptions::new("sqlite::memory:");
        options.max_connections(1);
        let db = Arc::new(Database::connect(options).await.unwrap());
        sync::migrate(&db).await.unwrap();

        db.execute_unprepared(
            "INSERT INTO kxed_search_outbox (id, index_name, item_key, created_at) \
             VALUES (1, 'retired', 'k1', 1000), (2, 'retired', 'k2', 1001)",
        )
        .await
        .unwrap();
        db.execute_unprepared(
            "INSERT INTO kxed_search_dead_letter (id, index_name, item_key, seq, reason, attempts, failed_at) \
             VALUES (10, 'articles', 'a1', 1, 'err', 3, 1000), \
                    (20, 'articles', 'a2', 2, 'err', 3, 1001), \
                    (30, 'retired', 'k1', 3, 'err', 3, 1002)",
        )
        .await
        .unwrap();

        let search = Arc::new(Search::new(
            ConfiguredSearchEngine::Memory(MemoryEngine::new()),
            db.clone(),
        ));
        let relay = SyncRelay::new(search, Arc::new(SyncRegistry::new()));

        let retry_all = preview_dead_retry(&relay, "articles".to_owned(), &[], true, None)
            .await
            .unwrap();
        assert_eq!(retry_all.to_json()["dry_run"], json!(true));
        assert_eq!(retry_all.to_json()["would_retry"], json!(2));
        assert_eq!(retry_all.to_json()["next"], serde_json::Value::Null);
        assert_dry_run_note(&retry_all);

        let retry_ids =
            preview_dead_retry(&relay, "articles".to_owned(), &[10, 30, 999], false, None)
                .await
                .unwrap();
        assert_eq!(retry_ids.to_json()["would_retry"], json!(1));
        assert_dry_run_note(&retry_ids);

        let relay_preview = preview_relay_run(&relay).await.unwrap();
        assert_eq!(relay_preview.to_json()["dry_run"], json!(true));
        assert_eq!(relay_preview.to_json()["would_process"], json!(0));
        assert_dry_run_note(&relay_preview);

        let purge_preview = preview_outbox_purge(&relay, "retired".to_owned())
            .await
            .unwrap();
        assert_eq!(purge_preview.to_json()["dry_run"], json!(true));
        assert_eq!(purge_preview.to_json()["would_purge_outbox"], json!(2));
        assert_eq!(
            purge_preview.to_json()["would_purge_dead_letters"],
            json!(1)
        );
        assert_dry_run_note(&purge_preview);

        // Verify zero mutations in outbox & dead letter tables.
        let remaining = backlogs(&*db).await.unwrap();
        let retired = remaining
            .iter()
            .find(|(name, _)| *name == "retired")
            .unwrap();
        assert_eq!(retired.1.pending, 2);
        assert_eq!(retired.1.dead_letters, 1);
        assert_eq!(
            relay
                .search()
                .dead_letters("articles", None, 10)
                .await
                .unwrap()
                .len(),
            2
        );
    }
}
