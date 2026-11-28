use crate::sync::engine::{BatchFault, KeyFault};
use crate::sync::import::seed;
use crate::sync::support::{Fixture, Item};
use kxed_plugins::seaorm::sea_orm::ConnectionTrait;
use kxed_plugins::search::sync::{ImportOptions, ImportState, PROGRESS_TABLE};
use kxed_plugins::search::Searchable;

async fn dead_letter_keys(fixture: &Fixture) -> Vec<String> {
    let letters = fixture
        .search
        .dead_letters(Item::INDEX, None, 10)
        .await
        .unwrap();
    letters.into_iter().map(|letter| letter.key).collect()
}

fn pages_of_two(max_pages: Option<u64>) -> ImportOptions {
    ImportOptions {
        page_size: Some(2),
        max_pages,
        ..ImportOptions::default()
    }
}

/// 一页的写入停在引擎里，期间另一次调用从同一断点导入完全部行，与断连后在后台跑完的旧页遇上续传、或并发 reindex 相同：旧页晚到的提交整页回滚并按进度行的断点继续，dead letter 只有一份，断点不退回旧页。
pub async fn a_page_committed_twice_keeps_one_dead_letter_and_the_later_checkpoint(
    fixture: &Fixture,
) {
    seed(fixture, 1..=4).await;
    fixture.engine.fail_key("1", KeyFault::Failed, 2);
    fixture.engine.fail_batches(BatchFault::Pause, 1);
    let stale = fixture.search.import::<Item>(pages_of_two(Some(1)));
    let resumed = async {
        fixture.engine.paused().await;
        let report = fixture.search.import::<Item>(pages_of_two(None)).await;
        fixture.engine.resume();
        report
    };
    let (stale, resumed) = tokio::join!(stale, resumed);
    assert!(resumed.unwrap().completed);
    let stale = stale.unwrap();
    assert_eq!((stale.completed, stale.failed, stale.rows), (false, 0, 4));
    assert_eq!(dead_letter_keys(fixture).await, ["1"]);
    let progress = fixture
        .search
        .sync_status(Item::INDEX)
        .await
        .unwrap()
        .import
        .unwrap();
    assert_eq!(
        (progress.state, progress.rows, progress.last_key.as_deref()),
        (ImportState::Done, 4, Some("4"))
    );
}

/// 一页的 dead letter 与断点同一事务：推进断点失败时一并回滚，续传重做这一页只记一次。
/// 用 SQLite 触发器让断点更新失败，只在 SQLite 上运行。
#[tokio::test]
async fn import_dead_letters_commit_with_the_checkpoint() {
    let fixture = crate::sync::support::sqlite().await;
    seed(&fixture, 1..=2).await;
    fixture.engine.fail_key("1", KeyFault::Failed, 2);
    let block = format!(
        "CREATE TRIGGER kxed_test_block_advance BEFORE UPDATE OF rows_done ON {PROGRESS_TABLE} \
         BEGIN SELECT RAISE(ABORT, 'scripted'); END"
    );
    fixture.db.execute_unprepared(&block).await.unwrap();
    let failed = fixture
        .search
        .import::<Item>(ImportOptions::default())
        .await;
    assert!(failed.is_err(), "{failed:?}");
    assert!(dead_letter_keys(&fixture).await.is_empty());

    fixture
        .db
        .execute_unprepared("DROP TRIGGER kxed_test_block_advance")
        .await
        .unwrap();
    let report = fixture
        .search
        .import::<Item>(ImportOptions::default())
        .await
        .unwrap();
    assert!(report.completed);
    assert_eq!(dead_letter_keys(&fixture).await, ["1"]);
}
