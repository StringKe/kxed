//! `--all` 的翻页合同，用一份假的死信存储证明：上界处截断并带 `next`、用它续读到底、按名清除不碰别的声明，中途失败时已处理的部分照常给出。

use super::list::{letters_table, listed, read_letters};
use super::purge::{purge_all, purge_outcome};
use super::retry::{replay_all, retry_outcome, Replayed};
use crate::task::{
    DeadLetter, DeadLetterCursor, DeadLetterFailure, DeadLetterPage, DeadLetterQuery,
    DeadLetterReplay, TaskControlError, TaskId,
};
use kxed_core::command::Output;
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::future::ready;
use std::time::{Duration, UNIX_EPOCH};

const TIMEOUT: TaskControlError = TaskControlError::Timeout;

fn id(order: u8) -> TaskId {
    TaskId::from_bytes([order; 16])
}

/// 第 `order` 毫秒进死信的一条记录。
fn letter(order: u8, name: &str) -> DeadLetter {
    DeadLetter {
        id: id(order),
        name: name.to_owned(),
        failed_at: UNIX_EPOCH + Duration::from_millis(u64::from(order)),
        failure: None,
    }
}

fn order(letter: &DeadLetter) -> u8 {
    let since = letter.failed_at.duration_since(UNIX_EPOCH);
    u8::try_from(since.expect("after the epoch").as_millis()).expect("a small order")
}

/// 游标文本是 `<边界>.<死信毫秒>.<id>`：按死信时刻定位，与真实存储一样不受删除影响。
fn cursor(order: u8) -> DeadLetterCursor {
    format!("999.{order}.{}", id(order))
        .parse()
        .expect("cursor text")
}

fn order_of(cursor: DeadLetterCursor) -> u8 {
    let text = cursor.to_string();
    let millis = text.split('.').nth(1).expect("cursor millis");
    millis.parse().expect("a small order")
}

/// 假存储的一页：`after` 之后至多 `limit` 条，满页时带 `next`，与 `TaskService::dead_letters` 同一口径；`cap` 模拟存储的页上限。
fn page(letters: &[DeadLetter], query: &DeadLetterQuery, cap: usize) -> DeadLetterPage {
    let after = query.after.map_or(0, order_of);
    let limit = query.limit.min(cap);
    let read: Vec<DeadLetter> = letters
        .iter()
        .filter(|letter| order(letter) > after)
        .filter(|letter| query.name.as_deref().is_none_or(|name| letter.name == name))
        .take(limit)
        .cloned()
        .collect();
    let next = (read.len() == limit).then(|| cursor(read.last().map_or(0, order)));
    DeadLetterPage {
        letters: read,
        next,
    }
}

/// 假的按页重放：页里每条死信换成序号加 100 的新 id。
fn replay_page(letters: &[DeadLetter], query: &DeadLetterQuery, cap: usize) -> DeadLetterReplay {
    let read = page(letters, query, cap);
    DeadLetterReplay {
        replayed: read
            .letters
            .iter()
            .map(|letter| (letter.id, id(order(letter) + 100)))
            .collect(),
        failed: Vec::new(),
        next: read.next,
        interrupted: None,
    }
}

fn ids(letters: &[DeadLetter]) -> Vec<TaskId> {
    letters.iter().map(|letter| letter.id).collect()
}

fn five(name: &str) -> Vec<DeadLetter> {
    (1..=5).map(|order| letter(order, name)).collect()
}

#[test]
fn dead_letter_pages_render_as_items_and_next_with_millisecond_times() {
    let id = TaskId::from_bytes([7; 16]);
    let letters = vec![DeadLetter {
        id,
        name: "Charge".to_owned(),
        failed_at: UNIX_EPOCH + Duration::from_millis(1_700_000_000_000),
        failure: Some(DeadLetterFailure {
            code: "card_declined",
            message: "Task failed: card declined".to_owned(),
        }),
    }];
    let page = letters_table(letters, None).to_json();
    assert_eq!(
        page,
        json!({"items": [{"id": id.to_string(), "name": "Charge", "failed_at_ms": 1_700_000_000_000_u64, "code": "card_declined", "message": "Task failed: card declined"}], "next": null})
    );
    assert_eq!(
        letters_table(Vec::new(), None).empty_message(),
        "No dead letters."
    );
}

#[tokio::test]
async fn list_all_stops_at_the_row_bound_with_a_cursor_that_reads_the_rest() {
    let letters = five("Charge");
    let fetch = |query: DeadLetterQuery| {
        ready(Ok::<_, TaskControlError>(page(
            &letters,
            &query,
            usize::MAX,
        )))
    };
    let first = DeadLetterQuery {
        name: None,
        after: None,
        limit: 2,
    };

    let (read, next) = read_letters(first.clone(), true, 3, fetch).await.unwrap();
    assert_eq!(ids(&read), [id(1), id(2), id(3)]);
    let next = next.expect("two more remain");
    let table = listed(read, Some(next), true, 3);
    assert_eq!(
        table.notes(),
        ["stopped after 3 dead letters; pass the next cursor to --after to continue"]
    );
    assert_eq!(table.to_json()["next"], json!(next.to_string()));

    let rest = DeadLetterQuery {
        after: Some(next),
        ..first.clone()
    };
    let (read, next) = read_letters(rest, true, 3, fetch).await.unwrap();
    assert_eq!(ids(&read), [id(4), id(5)]);
    assert_eq!(next, None);
    assert!(listed(read, next, true, 3).notes().is_empty());

    let (single, next) = read_letters(first, false, 3, fetch).await.unwrap();
    assert_eq!(ids(&single), [id(1), id(2)]);
    assert!(next.is_some(), "a full page carries its cursor");
    assert!(listed(single, next, false, 3).notes().is_empty());
}

#[tokio::test]
async fn retry_all_stops_at_the_row_bound_and_keeps_requeued_rows_when_storage_fails() {
    let letters = five("Charge");
    let replay =
        |query: DeadLetterQuery| ready(Ok::<_, TaskControlError>(replay_page(&letters, &query, 2)));
    let first = DeadLetterQuery {
        name: None,
        after: None,
        limit: 256,
    };

    let bounded = replay_all(first.clone(), 3, replay).await;
    assert_eq!(bounded.replayed.len(), 3);
    let next = bounded.next.expect("two more remain");
    let output = retry_outcome(bounded, 3).unwrap();
    assert!(!output.is_failed());
    let document = output.to_json();
    assert_eq!(document["items"].as_array().map(Vec::len), Some(3));
    assert_eq!(document["next"], json!(next.to_string()));
    assert_eq!(document["retried"], json!(3));
    let Output::Table(table) = output.body() else {
        panic!("retry renders a table");
    };
    assert_eq!(table.notes().len(), 1, "{:?}", table.notes());

    let rest = DeadLetterQuery {
        after: Some(next),
        ..first.clone()
    };
    let rest = replay_all(rest, 3, replay).await;
    let olds: Vec<TaskId> = rest.replayed.iter().map(|(old, _)| *old).collect();
    assert_eq!(olds, [id(4), id(5)]);
    assert_eq!((rest.next, rest.interrupted), (None, None));

    let calls = Cell::new(0);
    let failing = |query: DeadLetterQuery| {
        calls.set(calls.get() + 1);
        ready(if calls.get() == 2 {
            Err(TIMEOUT)
        } else {
            Ok(replay_page(&letters, &query, 2))
        })
    };
    let broken = replay_all(first.clone(), 10, failing).await;
    assert_eq!(broken.replayed.len(), 2);
    assert_eq!(broken.interrupted, Some(TIMEOUT));
    let resume = broken
        .next
        .expect("the cursor of the last page that was requeued");
    let output = retry_outcome(broken, 10).unwrap();
    assert_eq!(output.error(), Some(&TIMEOUT.into()));
    let document = output.to_json();
    assert_eq!(document["items"].as_array().map(Vec::len), Some(2));
    assert_eq!(document["next"], json!(resume.to_string()));

    let nothing = replay_all(first, 10, |_| ready(Err::<DeadLetterReplay, _>(TIMEOUT))).await;
    assert_eq!(retry_outcome(nothing, 10), Err(TIMEOUT.into()));
}

#[tokio::test]
async fn retry_all_prints_the_rows_requeued_before_an_in_page_interruption() {
    let letters = five("Charge");
    let first = DeadLetterQuery {
        name: None,
        after: None,
        limit: 256,
    };
    let interrupted = |query: DeadLetterQuery| {
        let mut page = replay_page(&letters, &query, 5);
        page.replayed.truncate(2);
        page.next = Some(cursor(2));
        page.interrupted = Some(TIMEOUT);
        ready(Ok::<_, TaskControlError>(page))
    };
    let broken = replay_all(first, 10, interrupted).await;
    assert_eq!(broken.replayed, [(id(1), id(101)), (id(2), id(102))]);
    assert_eq!(
        (broken.next, broken.interrupted),
        (Some(cursor(2)), Some(TIMEOUT))
    );
    let output = retry_outcome(broken, 10).unwrap();
    assert_eq!(output.error(), Some(&TIMEOUT.into()));
    let document = output.to_json();
    assert_eq!(document["items"][1]["new_id"], json!(id(102).to_string()));
    assert_eq!(document["next"], json!(cursor(2).to_string()));
}

#[test]
fn retry_keeps_the_new_ids_when_some_rows_fail() {
    let (old, new) = (id(1), id(2));
    let done = Replayed {
        replayed: vec![(old, new)],
        ..Replayed::default()
    };
    let done = retry_outcome(done, 10).unwrap();
    assert!(!done.is_failed());
    assert_eq!(
        done.to_json(),
        json!({"items": [{"old_id": old.to_string(), "new_id": new.to_string(), "error": null}], "next": null, "retried": 1})
    );
    let partial = Replayed {
        replayed: vec![(old, new)],
        failed: vec![(new, "Task instance was not found".to_owned())],
        ..Replayed::default()
    };
    let partial = retry_outcome(partial, 10).unwrap();
    assert!(partial.is_failed(), "a failed row exits 1");
    assert_eq!(partial.error(), None);
    assert_eq!(
        partial.to_json()["items"],
        json!([
            {"old_id": old.to_string(), "new_id": new.to_string(), "error": null},
            {"old_id": new.to_string(), "new_id": null, "error": "Task instance was not found"},
        ])
    );
}

#[tokio::test]
async fn purge_all_by_name_leaves_other_declarations_and_reports_the_count_when_interrupted() {
    let mixed = [
        (1, "Settle"),
        (2, "Refund"),
        (3, "Settle"),
        (4, "Refund"),
        (5, "Settle"),
    ];
    let store = RefCell::new(mixed.map(|(order, name)| letter(order, name)).to_vec());
    let list =
        |query: DeadLetterQuery| ready(Ok::<_, TaskControlError>(page(&store.borrow(), &query, 2)));
    let purge = |ids: Vec<TaskId>| {
        let mut letters = store.borrow_mut();
        let before = letters.len();
        letters.retain(|letter| !ids.contains(&letter.id));
        let purged = u64::try_from(before - letters.len()).expect("a small count");
        ready(Ok::<_, TaskControlError>(purged))
    };

    let done = purge_all(Some("Settle".to_owned()), 100, list, purge).await;
    assert_eq!((done.purged, done.more, done.aborted), (3, false, None));
    assert_eq!(ids(&store.borrow()), [id(2), id(4)], "Refund is untouched");
    let outcome = purge_outcome(done, 100).unwrap();
    assert_eq!(outcome.to_json(), json!({"purged": 3, "more": false}));
    let rest = purge_all(None, 100, list, purge).await;
    assert_eq!((rest.purged, rest.aborted), (2, None));
    assert!(store.borrow().is_empty());

    // 达到单次行数上限时截断并提示续接；已清除记录脱离列表，再次运行即处理剩余记录。
    store.replace(five("Settle"));
    let bounded = purge_all(None, 3, list, purge).await;
    assert_eq!((bounded.purged, bounded.more), (3, true));
    assert_eq!(ids(&store.borrow()), [id(4), id(5)]);
    let outcome = purge_outcome(bounded, 3).unwrap();
    assert_eq!(outcome.to_json(), json!({"purged": 3, "more": true}));
    match &outcome {
        Output::Record(record) => assert!(record.notes()[0].contains("again")),
        other => panic!("expected a record, got {other:?}"),
    }
    let rerun = purge_all(None, 3, list, purge).await;
    assert_eq!((rerun.purged, rerun.more), (2, false));

    store.replace(five("Settle"));
    let calls = Cell::new(0);
    let failing = |ids: Vec<TaskId>| {
        calls.set(calls.get() + 1);
        if calls.get() == 2 {
            return ready(Err(TIMEOUT));
        }
        purge(ids)
    };
    let broken = purge_all(None, 100, list, failing).await;
    assert_eq!((broken.purged, broken.aborted), (2, Some(TIMEOUT)));
    assert_eq!(ids(&store.borrow()), [id(3), id(4), id(5)]);
    let output = purge_outcome(broken, 100).unwrap();
    assert_eq!(output.to_json(), json!({"purged": 2, "more": false}));
    assert_eq!(output.error(), Some(&TIMEOUT.into()));

    let unreadable = |_| ready(Err::<DeadLetterPage, _>(TIMEOUT));
    let nothing = purge_all(None, 100, unreadable, purge).await;
    assert_eq!(purge_outcome(nothing, 100), Err(TIMEOUT.into()));
}
