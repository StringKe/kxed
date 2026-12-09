//! relay 的结算：各种推送结局的去向、尝试次数与死信、租约被接手与被取消的一轮、两个进程共用一个库。
//! 用命令进程的 harness 手动推进，每一轮的结果都可断言。

use crate::support::{
    manual, manual_with, outbox_rows, serving, sqlite, until_async, FakePush, Paid, Reply,
};
use kxed_core::Reject;
use kxed_plugins::notify::{
    NotifyRelay, NotifyStore, Recipient, RelayReport, MAX_REPLAY_ROWS, OUTBOX_TABLE,
};
use kxed_plugins::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection};
use std::collections::HashSet;

fn user() -> Recipient {
    crate::support::user("42")
}

#[tokio::test]
async fn offline_and_unconfirmed_pushes_are_settled_without_a_retry() {
    let db = sqlite();
    let push = FakePush::new();
    push.then(Reply::Offline).then(Reply::Unconfirmed);
    let mut running = manual(&db.url, &push).await;
    let store = running.require_state::<NotifyStore>().unwrap();
    let relay = running.require_state::<NotifyRelay>().unwrap();
    for invoice in 1..=3 {
        store.notify(&user(), Paid::push(invoice)).await.unwrap();
    }

    let report = relay.run_once(&running.app_state()).await.unwrap();
    let expected = RelayReport {
        claimed: 3,
        delivered: 1,
        offline: 1,
        unconfirmed: 1,
        ..RelayReport::default()
    };
    assert_eq!(report, expected);
    assert!(outbox_rows(&db.url).await.is_empty());
    let idle = relay.run_once(&running.app_state()).await.unwrap();
    assert_eq!(idle, RelayReport::default());
    let invoices: Vec<u64> = push
        .seen()
        .iter()
        .map(|(_, notice)| notice.body["invoice"].as_u64().unwrap())
        .collect();
    assert_eq!(invoices, [1, 2, 3], "one recipient is served in send order");
    running.shutdown().await.unwrap();
}

/// 连接发送队列一直满：每次失败计一次尝试并退避，次数用尽进死信，原因带上最后一次的拒绝。
#[tokio::test]
async fn a_rejected_push_retries_with_backoff_and_is_dead_lettered_at_the_limit() {
    let db = sqlite();
    let push = FakePush::new();
    push.always(Reply::Reject(Reject::Busy));
    let harness = serving(&db.url, &push).config_override("notify.max_attempts", 2);
    let mut running = manual_with(harness).await;
    let store = running.require_state::<NotifyStore>().unwrap();
    let relay = running.require_state::<NotifyRelay>().unwrap();
    let state = running.app_state();
    let sent = store.notify(&user(), Paid::push(1)).await.unwrap();

    let first = relay.run_once(&state).await.unwrap();
    assert_eq!((first.claimed, first.retried), (1, 1));
    assert_eq!(outbox_rows(&db.url).await, [(None, 1)]);
    until_async("the second attempt to give up", async || {
        relay.run_once(&state).await.unwrap().dead_lettered == 1
    })
    .await;

    assert!(outbox_rows(&db.url).await.is_empty());
    let letters = store.dead_letters(None, None, 10).await.unwrap();
    assert_eq!(letters.len(), 1);
    assert_eq!(
        (letters[0].notification_id.as_str(), letters[0].attempts),
        (sent.id.as_str(), 2)
    );
    assert!(
        letters[0].reason.starts_with("gave up after 2 attempts"),
        "{}",
        letters[0].reason
    );
    let status = store.status().await.unwrap();
    assert_eq!((status[0].pending, status[0].dead_letters), (0, 1));
    assert_eq!(push.seen().len(), 2);
    running.shutdown().await.unwrap();
}

/// 投递面关闭与这条通知无关：反复遇到也不计尝试次数，恢复后照常送达。
#[tokio::test]
async fn a_closed_delivery_path_refunds_the_attempt() {
    let db = sqlite();
    let push = FakePush::new();
    push.then(Reply::Reject(Reject::Closed))
        .then(Reply::Reject(Reject::Closed));
    let mut running = manual(&db.url, &push).await;
    let store = running.require_state::<NotifyStore>().unwrap();
    let relay = running.require_state::<NotifyRelay>().unwrap();
    let state = running.app_state();
    store.notify(&user(), Paid::push(1)).await.unwrap();

    let first = relay.run_once(&state).await.unwrap();
    assert_eq!((first.claimed, first.unavailable), (1, 1));
    assert_eq!(outbox_rows(&db.url).await, [(None, 0)]);
    until_async("the second closed round", async || {
        relay.run_once(&state).await.unwrap().unavailable == 1
    })
    .await;
    assert_eq!(outbox_rows(&db.url).await, [(None, 0)]);
    until_async("the delivery after the path reopens", async || {
        relay.run_once(&state).await.unwrap().delivered == 1
    })
    .await;
    assert!(store.dead_letters(None, None, 10).await.unwrap().is_empty());
    running.shutdown().await.unwrap();
}

/// 不同收件人并发投递，同时在途的收件人数不超过 `notify.delivery_concurrency`；一个推送结束才轮到下一个收件人。
#[tokio::test]
async fn recipients_are_pushed_concurrently_up_to_the_delivery_concurrency() {
    let db = sqlite();
    let push = FakePush::new();
    push.always(Reply::Hold);
    let harness = serving(&db.url, &push).config_override("notify.delivery_concurrency", 2);
    let mut running = manual_with(harness).await;
    let store = running.require_state::<NotifyStore>().unwrap();
    let relay = running.require_state::<NotifyRelay>().unwrap();
    for subject in ["1", "2", "3"] {
        let to = crate::support::user(subject);
        store.notify(&to, Paid::push(1)).await.unwrap();
    }

    let round = tokio::spawn({
        let (relay, state) = (relay.clone(), running.app_state());
        async move { relay.run_once(&state).await }
    });
    until_async("two recipients in flight", async || push.seen().len() == 2).await;
    push.release();
    until_async("the third recipient after a slot frees", async || {
        push.seen().len() == 3
    })
    .await;
    push.release();
    push.release();
    let report = round.await.unwrap().unwrap();
    assert_eq!((report.claimed, report.delivered), (3, 3));
    assert!(outbox_rows(&db.url).await.is_empty());
    running.shutdown().await.unwrap();
}

/// 结算晚于租约被接手：本令牌已不持有的行删不掉，留给接手者，不会被两个 relay 各结算一次。
#[tokio::test]
async fn a_row_taken_over_by_another_relay_is_left_to_its_new_owner() {
    let db = sqlite();
    let push = FakePush::new();
    push.then(Reply::Hold);
    let mut running = manual(&db.url, &push).await;
    let store = running.require_state::<NotifyStore>().unwrap();
    let relay = running.require_state::<NotifyRelay>().unwrap();
    let connection = running.require_state::<DatabaseConnection>().unwrap();
    store.notify(&user(), Paid::push(1)).await.unwrap();

    let round = tokio::spawn({
        let (relay, state) = (relay.clone(), running.app_state());
        async move { relay.run_once(&state).await }
    });
    until_async("the push to be in flight", async || push.seen().len() == 1).await;
    let takeover = format!("UPDATE {OUTBOX_TABLE} SET lease_owner = 'another relay'");
    connection.execute_unprepared(&takeover).await.unwrap();
    push.release();
    round.await.unwrap().unwrap();

    let rows = outbox_rows(&db.url).await;
    assert_eq!(rows, [(Some("another relay".to_owned()), 1)]);
    assert!(store.dead_letters(None, None, 10).await.unwrap().is_empty());
    running.shutdown().await.unwrap();
}

/// 手动推进的一轮被调用方丢弃：它领到的行在后台交还，尝试次数退还。
#[tokio::test]
async fn a_cancelled_round_surrenders_its_rows() {
    let db = sqlite();
    let push = FakePush::new();
    push.then(Reply::Hold);
    let mut running = manual(&db.url, &push).await;
    let store = running.require_state::<NotifyStore>().unwrap();
    let relay = running.require_state::<NotifyRelay>().unwrap();
    store.notify(&user(), Paid::push(1)).await.unwrap();

    let round = tokio::spawn({
        let (relay, state) = (relay.clone(), running.app_state());
        async move { relay.run_once(&state).await }
    });
    until_async("the push to be in flight", async || push.seen().len() == 1).await;
    round.abort();
    until_async("the cancelled round to give its row back", async || {
        outbox_rows(&db.url).await == [(None, 0)]
    })
    .await;
    let retried = relay.run_once(&running.app_state()).await.unwrap();
    assert_eq!((retried.claimed, retried.delivered), (1, 1));
    running.shutdown().await.unwrap();
}

/// 本进程未登记的通道名留在 outbox 等已登记它的进程消费，不计尝试也不进死信。
#[tokio::test]
async fn a_channel_unknown_to_this_process_stays_in_the_outbox() {
    let db = sqlite();
    let push = FakePush::new();
    let mut running = manual(&db.url, &push).await;
    let store = running.require_state::<NotifyStore>().unwrap();
    let relay = running.require_state::<NotifyRelay>().unwrap();
    let connection = running.require_state::<DatabaseConnection>().unwrap();
    let insert = format!(
        "INSERT INTO {OUTBOX_TABLE} (id, notification_id, channel, recipient_kind, recipient_id, name, body, created_at) \
         VALUES (1, 'n1', 'sms', 'user', '42', 'invoice_paid', '{{}}', 0)"
    );
    connection.execute_unprepared(&insert).await.unwrap();

    let report = relay.run_once(&running.app_state()).await.unwrap();
    assert_eq!((report.claimed, report.unavailable), (1, 1));
    assert_eq!(outbox_rows(&db.url).await, [(None, 0)]);
    assert!(push.seen().is_empty());
    let status = store.status().await.unwrap();
    let channels: Vec<&str> = status.iter().map(|row| row.channel.as_str()).collect();
    assert_eq!(channels, ["push", "sms"]);
    assert_eq!((status[1].pending, status[1].dead_letters), (1, 0));
    running.shutdown().await.unwrap();
}

/// 重放的死信按新的 outbox 行重新投递，通知 id 不变，客户端仍能据它去重。
#[tokio::test]
async fn replayed_dead_letters_are_delivered_again_under_the_same_notification_id() {
    let db = sqlite();
    let push = FakePush::new();
    push.then(Reply::Reject(Reject::Encode));
    let mut running = manual(&db.url, &push).await;
    let store = running.require_state::<NotifyStore>().unwrap();
    let relay = running.require_state::<NotifyRelay>().unwrap();
    let state = running.app_state();
    let sent = store.notify(&user(), Paid::push(1)).await.unwrap();

    let failed = relay.run_once(&state).await.unwrap();
    assert_eq!((failed.claimed, failed.dead_lettered), (1, 1));
    let replay = store.replay_dead_letters(None, None, MAX_REPLAY_ROWS).await;
    assert_eq!(
        (replay.replayed, replay.next, replay.interrupted),
        (1, None, None)
    );
    assert!(store.dead_letters(None, None, 10).await.unwrap().is_empty());
    assert_eq!(outbox_rows(&db.url).await, [(None, 0)]);

    let delivered = relay.run_once(&state).await.unwrap();
    assert_eq!((delivered.claimed, delivered.delivered), (1, 1));
    let ids: Vec<String> = push
        .seen()
        .into_iter()
        .map(|(_, notice)| notice.id)
        .collect();
    assert_eq!(ids, [sent.id.clone(), sent.id]);
    running.shutdown().await.unwrap();
}

/// 两个服务进程共用一个库，各自的后台 relay 靠租约分工：每条通知只推一次，outbox 排空。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_serving_relays_on_one_database_deliver_every_row_once() {
    const ROWS: u64 = 40;
    let db = sqlite();
    let push = FakePush::new();
    let mut first = serving(&db.url, &push).boot().await.unwrap();
    let mut second = serving(&db.url, &push).boot().await.unwrap();
    let relays = [
        first.require_state::<NotifyRelay>().unwrap(),
        second.require_state::<NotifyRelay>().unwrap(),
    ];
    assert_ne!(relays[0].owner(), relays[1].owner());
    let store = first.require_state::<NotifyStore>().unwrap();
    let mut sent = HashSet::new();
    for invoice in 0..ROWS {
        sent.insert(store.notify(&user(), Paid::push(invoice)).await.unwrap().id);
    }

    until_async("both relays to drain the outbox", async || {
        push.seen().len() as u64 >= ROWS && outbox_rows(&db.url).await.is_empty()
    })
    .await;
    let seen = push.seen();
    assert_eq!(seen.len() as u64, ROWS, "no row is pushed twice");
    let ids: HashSet<String> = seen.into_iter().map(|(_, notice)| notice.id).collect();
    assert_eq!(ids, sent);
    drop(relays);
    drop(store);
    first.shutdown().await.unwrap();
    second.shutdown().await.unwrap();
}
