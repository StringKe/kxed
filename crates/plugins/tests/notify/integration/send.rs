//! 发送：站内信与调用方的写入同一事务，在线推送在提交后由 relay 投递，一个通道失败不影响另一个。

use crate::support::{outbox_rows, serving, sqlite, until_async, user, FakePush, Paid, Reply};
use kxed_core::plugin::AppState;
use kxed_core::{AppCtx, AppErr, Reject, Uid};
use kxed_plugins::notify::{
    AppCtxNotify, Channels, Notification, NotifyError, NotifyStore, Recipient, MAX_BODY_BYTES,
};
use kxed_plugins::seaorm::sea_orm::{DatabaseConnection, TransactionTrait};
use serde_json::{json, Value};

async fn bodies(ctx: &AppCtx, of: &Recipient) -> Vec<Value> {
    let query = kxed_core::CursorQuery::from_uri(&"/inbox?limit=100".parse().unwrap()).unwrap();
    let page = ctx.notifications(of).page(&query).await.unwrap();
    page.data.into_iter().map(|row| row.body).collect()
}

#[tokio::test]
async fn a_notification_lands_in_the_inbox_and_reaches_the_online_user() {
    let db = sqlite();
    let push = FakePush::new();
    let mut running = serving(&db.url, &push).boot().await.unwrap();
    let ctx = running.app().clone();
    let to = user("42");

    let sent = ctx.notify(&to, Paid::both(7)).await.unwrap();
    assert_eq!(sent.id.len(), 19, "{}", sent.id);
    assert!(sent.id.bytes().all(|b| b.is_ascii_digit()), "{}", sent.id);
    assert_eq!(sent.channels, Channels::new().database().push());
    // 站内信随发送提交，不等 relay。
    assert_eq!(bodies(&ctx, &to).await, [json!({ "invoice": 7 })]);

    until_async("the push to reach the user", async || {
        push.seen().len() == 1
    })
    .await;
    let (uid, notice) = push.seen().remove(0);
    assert_eq!(
        uid, "user:42",
        "the push goes to the uid the framework binds for user:42"
    );
    assert_eq!(
        (notice.id, notice.name.as_str()),
        (sent.id, "invoice_paid"),
        "the pushed frame carries the notification id the inbox uses"
    );
    assert_eq!(notice.body, json!({ "invoice": 7, "toast": true }));
    until_async("the delivered row to leave the outbox", async || {
        outbox_rows(&db.url).await.is_empty()
    })
    .await;
    running.shutdown().await.unwrap();
}

/// 回滚的事务什么都不留下。「没有推送」用其后提交的一条作见证：relay 推到它时，回滚的那条早该先到。
#[tokio::test]
async fn a_rolled_back_transaction_sends_nothing_and_a_committed_one_delivers() {
    let db = sqlite();
    let push = FakePush::new();
    let mut running = serving(&db.url, &push).boot().await.unwrap();
    let ctx = running.app().clone();
    let connection = running.require_state::<DatabaseConnection>().unwrap();
    let to = user("42");

    let transaction = connection.begin().await.unwrap();
    ctx.notify(&to, Paid::both(1))
        .within(&transaction)
        .await
        .unwrap();
    transaction.rollback().await.unwrap();
    assert!(bodies(&ctx, &to).await.is_empty());

    let transaction = connection.begin().await.unwrap();
    let committed = ctx
        .notify(&to, Paid::both(2))
        .within(&transaction)
        .await
        .unwrap();
    assert!(
        outbox_rows(&db.url).await.is_empty(),
        "nothing is visible to the relay before the commit"
    );
    transaction.commit().await.unwrap();

    until_async("the committed push", async || !push.seen().is_empty()).await;
    let seen = push.seen();
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert_eq!(seen[0].1.id, committed.id);
    assert_eq!(bodies(&ctx, &to).await, [json!({ "invoice": 2 })]);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_failing_push_channel_leaves_the_inbox_intact() {
    let db = sqlite();
    let push = FakePush::new();
    push.always(Reply::Reject(Reject::TooLarge));
    let mut running = serving(&db.url, &push).boot().await.unwrap();
    let ctx = running.app().clone();
    let store = running.require_state::<NotifyStore>().unwrap();
    let to = user("42");

    let sent = ctx.notify(&to, Paid::both(9)).await.unwrap();
    until_async("the push to be dead-lettered", async || {
        let status = store.status().await.unwrap();
        status[0].dead_letters == 1 && status[0].pending == 0
    })
    .await;
    let letters = store.dead_letters(Some("push"), None, 10).await.unwrap();
    assert_eq!(letters.len(), 1);
    assert_eq!(letters[0].notification_id, sent.id);
    assert_eq!(letters[0].recipient, to);
    assert!(letters[0].reason.contains("size limit"), "{:?}", letters[0]);

    assert_eq!(bodies(&ctx, &to).await, [json!({ "invoice": 9 })]);
    assert_eq!(ctx.notifications(&to).unread_count().await.unwrap(), 1);
    running.shutdown().await.unwrap();
}

/// `via` 决定写什么：空集合不写，只走站内信时没有待投递行，只走推送时没有站内信。
#[tokio::test]
async fn the_channels_returned_by_via_decide_what_is_written() {
    let db = sqlite();
    let push = FakePush::new();
    push.always(Reply::Offline);
    let mut running = serving(&db.url, &push).boot().await.unwrap();
    let ctx = running.app().clone();
    let to = user("42");

    let muted = Paid {
        invoice: 1,
        via: Channels::new(),
    };
    let sent = ctx.notify(&to, muted).await.unwrap();
    assert!(sent.channels.is_empty());
    assert!(bodies(&ctx, &to).await.is_empty());

    ctx.notify(&to, Paid::database(2)).await.unwrap();
    assert!(outbox_rows(&db.url).await.is_empty());
    assert!(push.seen().is_empty());

    ctx.notify(&to, Paid::push(3)).await.unwrap();
    until_async("the offline push to be settled", async || {
        push.seen().len() == 1 && outbox_rows(&db.url).await.is_empty()
    })
    .await;
    assert_eq!(bodies(&ctx, &to).await, [json!({ "invoice": 2 })]);

    // 团队没有连接：站内信可以，推送在发送时就被拒绝。
    let team = Recipient::entity("team", "9");
    ctx.notify(&team, Paid::database(4)).await.unwrap();
    assert_eq!(bodies(&ctx, &team).await, [json!({ "invoice": 4 })]);
    let error = ctx.notify(&team, Paid::both(5)).await.unwrap_err();
    assert!(matches!(error, NotifyError::InvalidRequest(_)), "{error}");
    assert_eq!(bodies(&ctx, &team).await.len(), 1);
    running.shutdown().await.unwrap();
}

/// 只写站内信的通知提交后请求刷新收件人的页面；带推送的由 relay 推送时刷新，实体收件人没有页面，`.within` 的提交不在这里。
#[tokio::test]
async fn a_database_only_notification_refreshes_the_recipients_inbox() {
    let db = sqlite();
    let push = FakePush::new();
    push.always(Reply::Offline);
    let mut running = serving(&db.url, &push).boot().await.unwrap();
    let ctx = running.app().clone();
    let to = user("42");

    let stored = ctx.notify(&to, Paid::database(1)).await.unwrap();
    assert_eq!(push.refreshed(), [("user:42".to_owned(), stored.id)]);
    ctx.notify(&to, Paid::both(2)).await.unwrap();
    ctx.notify(Recipient::entity("team", "9"), Paid::database(3))
        .await
        .unwrap();
    let connection = running.require_state::<DatabaseConnection>().unwrap();
    let transaction = connection.begin().await.unwrap();
    ctx.notify(&to, Paid::database(4))
        .within(&transaction)
        .await
        .unwrap();
    transaction.commit().await.unwrap();
    until_async("the push of the second notification", async || {
        push.seen().len() == 1
    })
    .await;
    assert_eq!(push.refreshed().len(), 1, "{:?}", push.refreshed());
    running.shutdown().await.unwrap();
}

struct Huge;

impl Notification for Huge {
    const NAME: &'static str = "huge";

    fn via(&self, _to: &Recipient) -> Channels {
        Channels::new().database()
    }

    fn to_database(&self) -> Value {
        json!({ "text": "x".repeat(MAX_BODY_BYTES) })
    }
}

struct Unnamed;

impl Notification for Unnamed {
    const NAME: &'static str = "";

    fn via(&self, _to: &Recipient) -> Channels {
        Channels::new().database()
    }

    fn to_database(&self) -> Value {
        Value::Null
    }
}

#[tokio::test]
async fn invalid_notifications_are_rejected_before_anything_is_stored() {
    let db = sqlite();
    let mut running = serving(&db.url, &FakePush::new()).boot().await.unwrap();
    let ctx = running.app().clone();
    let to = user("42");

    let oversized = ctx.notify(&to, Huge).await.unwrap_err();
    assert!(oversized.to_string().contains("exceeds"), "{oversized}");
    let unnamed = ctx.notify(&to, Unnamed).await.unwrap_err();
    assert!(unnamed.to_string().contains("name"), "{unnamed}");
    let nobody = ctx
        .notify(Recipient::entity("team", ""), Paid::database(1))
        .await;
    assert!(matches!(nobody, Err(NotifyError::InvalidRequest(_))));
    assert!(bodies(&ctx, &to).await.is_empty());

    let response = AppErr::from(oversized);
    assert_eq!(
        (response.status().as_u16(), response.code()),
        (400, Some("notify_invalid_request"))
    );
    running.shutdown().await.unwrap();
}

/// 与 `ctx.livecell()?.notify` 收到同一个裸 uid 时的响应相同：400、同一个 code、同一句文案，两个 `notify` 都不静默丢弃。
#[tokio::test]
async fn a_bare_uid_is_rejected_like_the_livecell_notify() {
    let db = sqlite();
    let push = FakePush::new();
    let mut running = serving(&db.url, &push).boot().await.unwrap();
    let ctx = running.app().clone();

    let error = ctx
        .notify(Uid::from("42"), Paid::both(1))
        .await
        .unwrap_err();
    assert!(matches!(error, NotifyError::InvalidRequest(_)), "{error}");
    let response = AppErr::from(error);
    assert_eq!(
        (response.status().as_u16(), response.code()),
        (400, Some("notify_invalid_request"))
    );
    assert_eq!(
        response.to_string(),
        "recipient uid has no guard; pass identity.uid() or Uid::of(&guard, subject)"
    );
    assert!(push.seen().is_empty());
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_context_without_the_plugin_reports_the_missing_state() {
    let ctx = AppCtx::new(AppState::default());
    let to = user("42");
    let sent = ctx.notify(&to, Paid::database(1)).await;
    assert_eq!(sent, Err(NotifyError::NotRegistered));
    let unread = ctx.notifications(&to).unread_count().await;
    assert_eq!(unread, Err(NotifyError::NotRegistered));
    let response = AppErr::from(NotifyError::NotRegistered);
    assert_eq!(
        (response.status().as_u16(), response.code()),
        (500, Some("state_not_registered"))
    );
}
