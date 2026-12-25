//! 站内信：游标分页新的在前，未读计数、已读与删除都只作用于本人。

use crate::support::{FakePush, Paid, serving, sqlite};
use kxed_core::{AppCtx, AppErr, Collection, CursorQuery, PageMeta};
use kxed_plugins::notify::{AppCtxNotify, DatabaseNotification, NotifyError, Recipient};
use serde_json::{Value, json};

fn query(uri: &str) -> CursorQuery {
    CursorQuery::from_uri(&uri.parse().unwrap()).unwrap()
}

fn invoices(page: &Collection<DatabaseNotification>) -> Vec<Value> {
    page.data
        .iter()
        .map(|row| row.body["invoice"].clone())
        .collect()
}

async fn send(
    ctx: &AppCtx,
    to: &Recipient,
    invoices: std::ops::RangeInclusive<u64>,
) -> Vec<String> {
    let mut ids = Vec::new();
    for invoice in invoices {
        ids.push(ctx.notify(to, Paid::database(invoice)).await.unwrap().id);
    }
    ids
}

#[tokio::test]
async fn pages_run_newest_first_and_follow_the_next_link_to_the_end() {
    let db = sqlite();
    let mut running = serving(&db.url, &FakePush::new()).boot().await.unwrap();
    let ctx = running.app().clone();
    let alice = crate::support::user("alice");
    let ids = send(&ctx, &alice, 1..=5).await;
    send(&ctx, &crate::support::user("bob"), 100..=101).await;
    let mut sorted = ids.clone();
    sorted.sort();
    assert_eq!(sorted, ids, "ids order by send time");

    let inbox = ctx.notifications(&alice);
    let first = inbox.page(&query("/inbox?limit=2")).await.unwrap();
    assert_eq!(invoices(&first), [json!(5), json!(4)]);
    assert_eq!(first.data[0].name, "invoice_paid");
    assert!(first.data[0].read_at.is_none());
    assert!(matches!(
        first.meta,
        PageMeta::Cursor {
            has_more: true,
            limit: 2,
            ..
        }
    ));

    let second = inbox
        .page(&query(first.links.next.as_deref().unwrap()))
        .await
        .unwrap();
    assert_eq!(invoices(&second), [json!(3), json!(2)]);
    let last = inbox
        .page(&query(second.links.next.as_deref().unwrap()))
        .await
        .unwrap();
    assert_eq!(invoices(&last), [json!(1)]);
    assert!(matches!(
        last.meta,
        PageMeta::Cursor {
            has_more: false,
            next_cursor: None,
            ..
        }
    ));
    assert!(last.links.next.is_none());

    // 恰好读满一页而后面没有时不给下一页。
    let exact = inbox.page(&query("/inbox?limit=5")).await.unwrap();
    assert_eq!(exact.data.len(), 5);
    assert!(exact.links.next.is_none());
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn reading_and_deleting_only_touch_the_recipients_own_notifications() {
    let db = sqlite();
    let mut running = serving(&db.url, &FakePush::new()).boot().await.unwrap();
    let ctx = running.app().clone();
    let (alice, bob) = (crate::support::user("alice"), crate::support::user("bob"));
    let hers = send(&ctx, &alice, 1..=3).await;
    let his = send(&ctx, &bob, 10..=11).await;
    let (hers_inbox, his_inbox) = (ctx.notifications(&alice), ctx.notifications(&bob));
    assert_eq!(hers_inbox.unread_count().await.unwrap(), 3);

    // 别人的 id 标不了也删不掉。
    assert!(!hers_inbox.mark_read(&his[0]).await.unwrap());
    assert!(!hers_inbox.delete(&his[0]).await.unwrap());
    assert_eq!(his_inbox.unread_count().await.unwrap(), 2);

    assert!(hers_inbox.mark_read(&hers[0]).await.unwrap());
    assert!(
        !hers_inbox.mark_read(&hers[0]).await.unwrap(),
        "a second read changes nothing"
    );
    assert_eq!(hers_inbox.unread_count().await.unwrap(), 2);
    let unread = ctx.notifications(&alice).unread();
    let page = unread.page(&query("/inbox")).await.unwrap();
    assert_eq!(invoices(&page), [json!(3), json!(2)]);
    let all = hers_inbox.page(&query("/inbox")).await.unwrap();
    assert_eq!(all.data.len(), 3);
    assert!(
        all.data[2]
            .read_at
            .is_some_and(|at| at >= all.data[2].created_at)
    );

    assert_eq!(hers_inbox.mark_all_read().await.unwrap(), 2);
    assert_eq!(hers_inbox.unread_count().await.unwrap(), 0);
    assert_eq!(his_inbox.unread_count().await.unwrap(), 2);

    assert!(hers_inbox.delete(&hers[1]).await.unwrap());
    assert!(!hers_inbox.delete(&hers[1]).await.unwrap());
    let left = hers_inbox.page(&query("/inbox")).await.unwrap();
    assert_eq!(invoices(&left), [json!(3), json!(1)]);
    assert_eq!(
        his_inbox.page(&query("/inbox")).await.unwrap().data.len(),
        2
    );
    running.shutdown().await.unwrap();
}

/// 游标只是编码：换成别的列表的游标得到 400，而不是一页错位的数据。
#[tokio::test]
async fn a_cursor_from_another_list_is_a_bad_request() {
    let db = sqlite();
    let mut running = serving(&db.url, &FakePush::new()).boot().await.unwrap();
    let ctx = running.app().clone();
    let foreign = kxed_core::Cursor::new(vec![json!(17), json!("2026-01-01")]);
    let uri = format!("/inbox?after={}", foreign.token());
    let error = ctx
        .notifications(crate::support::user("alice"))
        .page(&query(&uri))
        .await
        .unwrap_err();
    assert!(matches!(error, NotifyError::InvalidRequest(_)), "{error}");
    assert_eq!(AppErr::from(error).status().as_u16(), 400);
    running.shutdown().await.unwrap();
}
