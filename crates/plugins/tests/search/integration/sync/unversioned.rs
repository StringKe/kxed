use crate::sync::engine::{BatchFault, KeyFault};
use crate::sync::import::seed;
use crate::sync::support::{settings, Fixture, Item};
use kxed_plugins::seaorm::sea_orm::ConnectionTrait;
use kxed_plugins::search::sync::{ImportOptions, SyncSettings, DEAD_LETTER_TABLE};
use kxed_plugins::search::{Scope, SearchError, SearchRequest, Searchable};
use std::time::{Duration, Instant};

async fn titled(fixture: &Fixture, text: &str) -> Vec<String> {
    let request = SearchRequest::new(Scope::global()).text(text);
    fixture.search.keys::<Item>(request).await.unwrap().keys
}

async fn pending(fixture: &Fixture) -> u64 {
    fixture
        .search
        .sync_status(Item::INDEX)
        .await
        .unwrap()
        .pending
}

/// 导入一页的写入在引擎里停住，期间业务行被改并由 relay 写入新值，之后才让这次写入按 `fault` 继续。
async fn import_across_a_relay_write(fixture: &Fixture, fault: BatchFault) {
    fixture.engine.without_external_versions();
    seed(fixture, 1..=2).await;
    fixture.engine.fail_batches(fault, 1);
    let relay = fixture.relay();
    let import = fixture.search.import::<Item>(ImportOptions::default());
    let change = async {
        fixture.engine.paused().await;
        fixture.update(1, "renamed", false).await;
        assert_eq!(relay.run_once().await.unwrap().applied, 1);
        assert_eq!(titled(fixture, "renamed").await, ["1"]);
        fixture.engine.resume();
    };
    let (report, ()) = tokio::join!(import, change);
    assert!(report.unwrap().completed);
}

/// 无外部版本的引擎上导入一页整批不可达：退避后按 key 重读业务行再写，不用读页时的旧快照覆盖 relay 已写入的新值。
pub async fn an_unversioned_import_retry_rereads_the_rows(fixture: &Fixture) {
    import_across_a_relay_write(fixture, BatchFault::PauseUnavailable).await;
    assert_eq!(titled(fixture, "renamed").await, ["1"]);
    assert_eq!(
        pending(fixture).await,
        0,
        "the retry already wrote the current row"
    );
}

/// 无外部版本的引擎上导入写入晚于 relay 落地、旧快照覆盖了新值：写后重读发现差异，把该 key 交给 relay 再写一次当前状态。
pub async fn an_unversioned_import_requeues_rows_changed_during_its_write(fixture: &Fixture) {
    import_across_a_relay_write(fixture, BatchFault::Pause).await;
    assert!(
        titled(fixture, "renamed").await.is_empty(),
        "the import overwrote the relay write"
    );
    assert_eq!(pending(fixture).await, 1);

    fixture
        .relay()
        .drain_for(Duration::from_secs(10))
        .await
        .unwrap();
    assert_eq!(titled(fixture, "renamed").await, ["1"]);
    assert_eq!(pending(fixture).await, 0);
}

/// 一页的写入停在引擎里，期间另一次调用导入完这一页、relay 写入 key 2 的新值，旧页随后用旧快照覆盖它：后到的提交不写 dead letter，变化的 key 与断点判定同一事务进 outbox。用 SQLite 触发器让 dead letter 写入失败，只在 SQLite 上运行。
#[tokio::test]
async fn a_late_unversioned_page_requeues_without_writing_dead_letters() {
    let fixture = crate::sync::support::sqlite().await;
    fixture.engine.without_external_versions();
    seed(&fixture, 1..=2).await;
    fixture.engine.fail_key("1", KeyFault::Failed, 2);
    fixture.engine.fail_batches(BatchFault::Pause, 1);
    let stale = fixture.search.import::<Item>(ImportOptions::default());
    let winner = async {
        fixture.engine.paused().await;
        let report = fixture.search.import::<Item>(ImportOptions::default());
        assert!(report.await.unwrap().completed);
        let block = format!(
            "CREATE TRIGGER kxed_test_block_dead_letter BEFORE INSERT ON {DEAD_LETTER_TABLE} \
             BEGIN SELECT RAISE(ABORT, 'scripted'); END"
        );
        fixture.db.execute_unprepared(&block).await.unwrap();
        fixture.update(2, "renamed", false).await;
        assert_eq!(fixture.relay().run_once().await.unwrap().applied, 1);
        fixture.engine.resume();
    };
    let (stale, ()) = tokio::join!(stale, winner);
    stale.unwrap();
    assert!(titled(&fixture, "renamed").await.is_empty());
    assert_eq!(pending(&fixture).await, 1);

    fixture
        .relay()
        .drain_for(Duration::from_secs(10))
        .await
        .unwrap();
    assert_eq!(titled(&fixture, "renamed").await, ["2"]);
    let letters = fixture
        .search
        .dead_letters(Item::INDEX, None, 10)
        .await
        .unwrap();
    let keys: Vec<_> = letters.into_iter().map(|letter| letter.key).collect();
    assert_eq!(keys, ["1"]);
}

/// 一页拆成单条 chunk，第一个 chunk 到达引擎时停住。
async fn seed_single_chunks(fixture: &Fixture) {
    fixture.engine.without_external_versions();
    fixture.engine.limit_batch_docs(1);
    seed(fixture, 1..=2).await;
    fixture.engine.fail_batches(BatchFault::Pause, 1);
}

/// 第一个 chunk 停住期间 relay 写入 key 1 的新值，放行后导入用旧快照覆盖它；`next` 是第二个 chunk 的故障。
async fn overwrite_the_first_chunk(fixture: &Fixture, next: BatchFault) {
    fixture.engine.paused().await;
    fixture.update(1, "renamed", false).await;
    assert_eq!(fixture.relay().run_once().await.unwrap().applied, 1);
    fixture.engine.fail_batches(next, 1);
    fixture.engine.resume();
}

/// 第一个 chunk 覆盖了 relay 的新值、第二个 chunk 停住时调用方丢弃导入：写后重读与断点仍在独立 task 里提交，key 1 交给 relay 再写一次。
pub async fn a_dropped_unversioned_import_still_requeues_overwritten_rows(fixture: &Fixture) {
    seed_single_chunks(fixture).await;
    let import = fixture.search.import::<Item>(ImportOptions::default());
    let overwrite = async {
        overwrite_the_first_chunk(fixture, BatchFault::Pause).await;
        fixture.engine.paused().await;
    };
    tokio::select! {
        biased;
        () = overwrite => {}
        report = import => panic!("the import finished while a chunk was paused: {report:?}"),
    }
    assert!(titled(fixture, "renamed").await.is_empty());
    fixture.engine.resume();
    let deadline = Instant::now() + crate::support::EVENT_LIMIT;
    while pending(fixture).await == 0 {
        assert!(
            Instant::now() < deadline,
            "the overwritten key was not requeued"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    fixture
        .relay()
        .drain_for(Duration::from_secs(10))
        .await
        .unwrap();
    assert_eq!(titled(fixture, "renamed").await, ["1"]);
}

/// 第二个 chunk 不可达且 `max_attempts = 1`：导入返回错误、断点不推进，第一个 chunk 覆盖掉的 key 1 仍以新序号交给 relay。
pub async fn a_failed_unversioned_import_page_requeues_its_written_chunks(fixture: &Fixture) {
    seed_single_chunks(fixture).await;
    let once = fixture.handle(SyncSettings {
        max_attempts: 1,
        ..settings()
    });
    let import = once.import::<Item>(ImportOptions::default());
    let overwrite = overwrite_the_first_chunk(fixture, BatchFault::Unavailable);
    let (failed, ()) = tokio::join!(import, overwrite);
    assert_eq!(failed, Err(SearchError::Unavailable));
    assert!(titled(fixture, "renamed").await.is_empty());
    assert_eq!(pending(fixture).await, 1);

    fixture
        .relay()
        .drain_for(Duration::from_secs(10))
        .await
        .unwrap();
    assert_eq!(titled(fixture, "renamed").await, ["1"]);
}
