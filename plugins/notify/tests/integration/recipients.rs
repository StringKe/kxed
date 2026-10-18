//! 连接 uid 带 guard 之前写下的用户收件人：旧行的推送仍按裸 subject 投递，`notify recipient update` 把三张表的旧行改写成
//! `Recipient::user_of(guard, subject)`，重跑只处理剩下的旧行，滚动发布期间旧进程新写的行再跑一次即可。

use crate::commands::{args, run};
use crate::support::{manual, sqlite, user, FakePush};
use kxed_core::GuardName;
use kxed_plugin_notify::{
    AppCtxNotify, NotifyRelay, NotifyStore, RecipientUpdate, DEAD_LETTER_TABLE,
    NOTIFICATIONS_TABLE, OUTBOX_TABLE,
};
use kxed_plugin_seaorm::sea_orm::{ConnectionTrait, DatabaseConnection};
use serde_json::json;

/// 旧版本写下的一行：种类 `user`，id 是裸 subject。
pub(crate) async fn legacy(db: &DatabaseConnection, table: &str, seq: u32) {
    let sql = match table {
        NOTIFICATIONS_TABLE => format!(
            "INSERT INTO {table} (id, recipient_kind, recipient_id, name, body, created_at) \
             VALUES ('legacy{seq}', 'user', '42', 'invoice_paid', '{{\"invoice\":{seq}}}', {seq})"
        ),
        OUTBOX_TABLE => format!(
            "INSERT INTO {table} (notification_id, channel, recipient_kind, recipient_id, name, body, created_at) \
             VALUES ('legacy{seq}', 'push', 'user', '42', 'invoice_paid', '{{}}', {seq})"
        ),
        _ => format!(
            "INSERT INTO {table} (outbox_id, notification_id, channel, recipient_kind, recipient_id, name, body, \
             reason, attempts, failed_at) VALUES ({seq}, 'legacy{seq}', 'push', 'user', '42', 'invoice_paid', '{{}}', \
             'encode', 1, {seq})"
        ),
    };
    db.execute_unprepared(&sql).await.unwrap();
}

#[tokio::test]
async fn legacy_user_rows_are_rewritten_once_and_a_rerun_picks_up_late_ones() {
    let db = sqlite();
    let push = FakePush::new();
    let mut running = manual(&db.url, &push).await;
    let ctx = running.app().clone();
    let store = running.require_state::<NotifyStore>().unwrap();
    let relay = running.require_state::<NotifyRelay>().unwrap();
    let connection = running.require_state::<DatabaseConnection>().unwrap();
    let guard = GuardName::new("user").unwrap();

    // 旧行的推送按旧进程登记的裸 subject 投递。
    legacy(&connection, OUTBOX_TABLE, 1).await;
    relay.run_once(&running.app_state()).await.unwrap();
    assert_eq!(push.seen()[0].0, "42");

    for table in [NOTIFICATIONS_TABLE, OUTBOX_TABLE, DEAD_LETTER_TABLE] {
        legacy(&connection, table, 2).await;
    }
    let inbox = ctx.notifications(&user("42"));
    assert_eq!(inbox.unread_count().await.unwrap(), 0);
    let first = store.update_legacy_recipients(&guard, 2).await;
    assert_eq!(
        (first.updated, first.more, first.interrupted),
        (2, true, None)
    );
    let rest = store.update_legacy_recipients(&guard, 2).await;
    assert_eq!(
        rest,
        RecipientUpdate {
            updated: 1,
            ..RecipientUpdate::default()
        }
    );
    assert_eq!(inbox.unread_count().await.unwrap(), 1);
    let letters = store.dead_letters(None, None, 10).await.unwrap();
    assert_eq!(letters[0].recipient, user("42"));
    relay.run_once(&running.app_state()).await.unwrap();
    assert_eq!(push.seen()[1].0, "user:42");

    // 改写过的行不再匹配：重跑不会写成 `user:user:42`，只处理此后旧进程新写的行。
    let update = ["notify", "recipient", "update"];
    let again = run(&ctx, &update, &args(&[("guard", "user")]))
        .await
        .unwrap();
    assert_eq!(again.to_json(), json!({ "updated": 0, "more": false }));
    legacy(&connection, NOTIFICATIONS_TABLE, 3).await;
    let late = run(&ctx, &update, &args(&[("guard", "user")]))
        .await
        .unwrap();
    assert_eq!(late.to_json(), json!({ "updated": 1, "more": false }));
    assert_eq!(inbox.unread_count().await.unwrap(), 2);
    assert!(run(&ctx, &update, &args(&[("guard", "User")]))
        .await
        .is_err());
    running.shutdown().await.unwrap();
}
