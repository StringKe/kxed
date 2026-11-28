//! 同一条主线在真实的 PostgreSQL、MySQL 或 TiDB 上：迁移往返、发送与分页、死信的重放与删除、两个 relay 分工、无 guard 前缀收件人规整、255 列宽下的规整失败与加宽后重跑、规整被打断后重跑、子进程 relay 的崩溃与冻结。
//! `KXED_TEST_NOTIFY_DATABASE_URL` 指向可丢弃的测试库，开头会回滚并重建通知的三张表。

use crate::column_width::narrow_column_update_on;
use crate::processes::relays_survive_kill_and_stop_on;
use crate::recipients::{bare_user, interrupted_update_on};
use crate::support::{manual, outbox_rows, serving, until_async, user, FakePush, Paid, Reply};
use kxed_core::{CursorQuery, GuardName, Reject};
use kxed_plugins::notify::{
    AppCtxNotify, NotifyRelay, NotifyStore, RecipientUpdate, DEAD_LETTER_TABLE, MAX_REPLAY_ROWS,
    NOTIFICATIONS_TABLE, OUTBOX_TABLE,
};
use kxed_plugins::seaorm::sea_orm::DatabaseConnection;
use kxed_plugins::seaorm::SeaOrmMigrations;
use std::collections::HashSet;
use std::time::{Duration, SystemTime};

fn url() -> String {
    std::env::var("KXED_TEST_NOTIFY_DATABASE_URL").expect(
        "set KXED_TEST_NOTIFY_DATABASE_URL to a disposable PostgreSQL, MySQL or TiDB database",
    )
}

/// 回滚全部迁移再执行一次：证明每个 `down` 可用，并让每次运行从空表开始。
async fn reset(url: &str) {
    let mut running = manual(url, &FakePush::new()).await;
    let migrations = running.require_state::<SeaOrmMigrations>().unwrap();
    let all = migrations.status().await.unwrap().len();
    assert_eq!(migrations.reset().await.unwrap().len(), all);
    assert_eq!(migrations.up(None).await.unwrap().len(), all);
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs KXED_TEST_NOTIFY_DATABASE_URL pointing at a disposable shared database"]
async fn shared_database_contract() {
    let url = url();
    reset(&url).await;
    let (alice, bob) = (user("alice"), user("bob"));

    // 手动推进：站内信立即可读，推送的拒绝进死信，重放后送达。
    let push = FakePush::new();
    push.then(Reply::Reject(Reject::Encode));
    let mut running = manual(&url, &push).await;
    let ctx = running.app().clone();
    let store = running.require_state::<NotifyStore>().unwrap();
    let relay = running.require_state::<NotifyRelay>().unwrap();
    let mut sent = Vec::new();
    for invoice in 1..=3 {
        sent.push(ctx.notify(&alice, Paid::both(invoice)).await.unwrap().id);
    }
    ctx.notify(&bob, Paid::database(9)).await.unwrap();

    let query = |uri: &str| CursorQuery::from_uri(&uri.parse().unwrap()).unwrap();
    let inbox = ctx.notifications(&alice);
    let first = inbox.page(&query("/inbox?limit=2")).await.unwrap();
    let ids: Vec<&str> = first.data.iter().map(|row| row.id.as_str()).collect();
    assert_eq!(ids, [sent[2].as_str(), sent[1].as_str()]);
    let rest = inbox
        .page(&query(first.links.next.as_deref().unwrap()))
        .await
        .unwrap();
    assert_eq!(rest.data.len(), 1);
    assert!(rest.links.next.is_none());
    assert!(inbox.mark_read(&sent[0]).await.unwrap());
    assert_eq!(inbox.unread_count().await.unwrap(), 2);
    assert_eq!(inbox.mark_all_read().await.unwrap(), 2);
    assert_eq!(ctx.notifications(&bob).unread_count().await.unwrap(), 1);

    let round = relay.run_once(&running.app_state()).await.unwrap();
    assert_eq!(
        (round.claimed, round.dead_lettered, round.delivered),
        (3, 1, 2)
    );
    let status = store.status().await.unwrap();
    assert_eq!((status[0].pending, status[0].dead_letters), (0, 1));
    let replay = store.replay_dead_letters(None, None, MAX_REPLAY_ROWS).await;
    assert_eq!((replay.replayed, replay.interrupted), (1, None));
    let again = relay.run_once(&running.app_state()).await.unwrap();
    assert_eq!((again.claimed, again.delivered), (1, 1));
    assert!(outbox_rows(&url).await.is_empty());

    // 死信按 id 删除与按移入时刻到期删除，在本方言上各删一条。
    push.then(Reply::Reject(Reject::Encode))
        .then(Reply::Reject(Reject::Encode));
    ctx.notify(&alice, Paid::push(4)).await.unwrap();
    ctx.notify(&alice, Paid::push(5)).await.unwrap();
    let failed = relay.run_once(&running.app_state()).await.unwrap();
    assert_eq!(failed.dead_lettered, 2);
    let letters = store.dead_letters(None, None, 10).await.unwrap();
    assert_eq!(letters.len(), 2);
    assert_eq!(
        store
            .purge_dead_letters(&[letters[0].id, u64::MAX >> 1])
            .await
            .unwrap(),
        1
    );
    let hour = Duration::from_secs(3600);
    assert_eq!(
        store
            .prune_dead_letters(SystemTime::now() - hour, 256)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        store
            .prune_dead_letters(SystemTime::now() + hour, 256)
            .await
            .unwrap(),
        1
    );
    assert!(store.dead_letters(None, None, 10).await.unwrap().is_empty());
    drop((store, relay));
    running.shutdown().await.unwrap();

    // 两个服务进程的后台 relay 共用这个库：每条只推一次。
    const ROWS: u64 = 40;
    let shared = FakePush::new();
    let mut one = serving(&url, &shared).boot().await.unwrap();
    let mut two = serving(&url, &shared).boot().await.unwrap();
    let store = one.require_state::<NotifyStore>().unwrap();
    let mut expected = HashSet::new();
    for invoice in 0..ROWS {
        expected.insert(store.notify(&bob, Paid::push(invoice)).await.unwrap().id);
    }
    until_async("both relays to drain the outbox", async || {
        shared.seen().len() as u64 >= ROWS && outbox_rows(&url).await.is_empty()
    })
    .await;
    let seen = shared.seen();
    assert_eq!(seen.len() as u64, ROWS, "no row is pushed twice");
    let ids: HashSet<String> = seen.into_iter().map(|(_, notice)| notice.id).collect();
    assert_eq!(ids, expected);
    drop(store);
    one.shutdown().await.unwrap();
    two.shutdown().await.unwrap();

    // 无 guard 前缀的 `user` 记录：三张表各一行，在本方言上规整一次，重跑没有剩余。
    let mut running = manual(&url, &FakePush::new()).await;
    let store = running.require_state::<NotifyStore>().unwrap();
    let connection = running.require_state::<DatabaseConnection>().unwrap();
    for table in [NOTIFICATIONS_TABLE, OUTBOX_TABLE, DEAD_LETTER_TABLE] {
        bare_user(&connection, table, 7).await;
    }
    let guard = GuardName::new("user").unwrap();
    let first = store.update_legacy_recipients(&guard, 10).await;
    assert_eq!(
        (first.updated, first.more, first.interrupted),
        (3, false, None)
    );
    let again = store.update_legacy_recipients(&guard, 10).await;
    assert_eq!(again, RecipientUpdate::default());
    let inbox = running.app().notifications(user("42"));
    assert_eq!(inbox.unread_count().await.unwrap(), 1);
    drop((store, connection));
    running.shutdown().await.unwrap();

    // 列宽为 VARCHAR(255) 时接近上限的 subject 加前缀后写不下，执行加宽迁移后重跑成功。
    narrow_column_update_on(&url).await;
    reset(&url).await;

    // 改写被存储错误打断后重跑，与三个子进程 relay 的 SIGKILL 与 SIGSTOP，各从空表开始。
    reset(&url).await;
    interrupted_update_on(&url).await;
    reset(&url).await;
    relays_survive_kill_and_stop_on(&url).await;
}
