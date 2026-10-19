//! 连接 uid 带 guard 之前写下的用户收件人：旧行不按裸 subject 推送、记成死信，`notify recipient update` 把三张表的旧行改写成
//! `Recipient::user_of(guard, subject)`，重跑只处理剩下的旧行，滚动发布期间旧进程新写的行再跑一次即可。

use crate::commands::{args, run};
use crate::support::{manual, sqlite, user, FakePush};
use kxed_core::GuardName;
use kxed_plugin_notify::{
    AppCtxNotify, NotifyRelay, NotifyStore, RecipientUpdate, DEAD_LETTER_TABLE,
    NOTIFICATIONS_TABLE, OUTBOX_TABLE,
};
use kxed_plugin_seaorm::sea_orm::{ConnectionTrait, DatabaseConnection, Statement};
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

/// 多 guard 应用里裸 subject 会推到别的 guard 的同名连接：旧行一次也不推，原样记成死信，改写后重放才按 `user:42` 推出。
#[tokio::test]
async fn a_legacy_push_row_is_never_pushed_to_a_bare_subject() {
    let db = sqlite();
    let push = FakePush::new();
    let mut running = manual(&db.url, &push).await;
    let store = running.require_state::<NotifyStore>().unwrap();
    let relay = running.require_state::<NotifyRelay>().unwrap();
    let connection = running.require_state::<DatabaseConnection>().unwrap();
    legacy(&connection, OUTBOX_TABLE, 1).await;
    relay.run_once(&running.app_state()).await.unwrap();
    assert_eq!(push.seen().len(), 0, "a bare subject is never pushed");
    let letters = store.dead_letters(None, None, 10).await.unwrap();
    assert_eq!(letters.len(), 1);
    assert_eq!(letters[0].recipient.kind(), "user");
    assert!(
        letters[0].reason.contains("notify recipient update"),
        "{}",
        letters[0].reason
    );

    let guard = GuardName::new("user").unwrap();
    let update = store.update_legacy_recipients(&guard, 10).await;
    assert_eq!(update.updated, 1);
    let replayed = store.replay_dead_letters(None, None, 10).await;
    assert_eq!(replayed.replayed, 1);
    relay.run_once(&running.app_state()).await.unwrap();
    let seen = push.seen();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].0, "user:42");
    drop((store, relay, connection));
    running.shutdown().await.unwrap();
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

    for table in [NOTIFICATIONS_TABLE, OUTBOX_TABLE, DEAD_LETTER_TABLE] {
        legacy(&connection, table, 2).await;
    }
    let inbox = ctx.notifications(user("42"));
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
    assert_eq!(push.seen()[0].0, "user:42");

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

/// 一批改写中途被存储错误打断：此前提交的批次计入 `updated`，命令先输出条数再按错误退出，出错的那一批整批回滚；
/// 故障排除后重跑把剩下的旧行改完，再跑没有剩余。故障由只拒绝一行改写的 SQLite trigger 注入。
#[tokio::test]
async fn an_update_interrupted_by_the_store_reports_its_progress_and_a_rerun_converges() {
    let db = sqlite();
    let push = FakePush::new();
    let mut running = manual(&db.url, &push).await;
    let ctx = running.app().clone();
    let store = running.require_state::<NotifyStore>().unwrap();
    let connection = running.require_state::<DatabaseConnection>().unwrap();
    let guard = GuardName::new("user").unwrap();
    legacy(&connection, NOTIFICATIONS_TABLE, 1).await;
    legacy(&connection, NOTIFICATIONS_TABLE, 2).await;
    legacy(&connection, OUTBOX_TABLE, 3).await;
    connection
        .execute_unprepared(&format!(
            "INSERT INTO {OUTBOX_TABLE} (notification_id, channel, recipient_kind, recipient_id, name, body, created_at) \
             VALUES ('legacy4', 'push', 'user', 'refused', 'invoice_paid', '{{}}', 4)"
        ))
        .await
        .unwrap();
    connection
        .execute_unprepared(&format!(
            "CREATE TRIGGER refuse_rewrite BEFORE UPDATE ON {OUTBOX_TABLE} \
             WHEN OLD.recipient_id = 'refused' BEGIN SELECT RAISE(ABORT, 'injected failure'); END"
        ))
        .await
        .unwrap();

    let update = ["notify", "recipient", "update"];
    let interrupted = run(&ctx, &update, &args(&[("guard", "user")]))
        .await
        .unwrap();
    assert!(interrupted.is_failed());
    assert!(interrupted.error().is_some(), "{interrupted:?}");
    assert_eq!(
        interrupted.to_json(),
        json!({ "updated": 2, "more": false })
    );
    assert_eq!(legacy_left(&connection, OUTBOX_TABLE).await, 2);
    let inbox = ctx.notifications(user("42"));
    assert_eq!(inbox.unread_count().await.unwrap(), 2);

    let stuck = store.update_legacy_recipients(&guard, 10).await;
    assert_eq!((stuck.updated, stuck.more), (0, false));
    assert!(stuck.interrupted.is_some(), "{stuck:?}");
    connection
        .execute_unprepared("DROP TRIGGER refuse_rewrite")
        .await
        .unwrap();
    let rest = store.update_legacy_recipients(&guard, 10).await;
    assert_eq!(
        rest,
        RecipientUpdate {
            updated: 2,
            ..RecipientUpdate::default()
        }
    );
    assert_eq!(legacy_left(&connection, OUTBOX_TABLE).await, 0);
    let again = store.update_legacy_recipients(&guard, 10).await;
    assert_eq!(again, RecipientUpdate::default());
    drop((store, connection));
    running.shutdown().await.unwrap();
}

async fn legacy_left(db: &DatabaseConnection, table: &str) -> i64 {
    let sql = format!("SELECT COUNT(*) FROM {table} WHERE recipient_kind = 'user'");
    let row = db
        .query_one_raw(Statement::from_string(db.get_database_backend(), sql))
        .await
        .unwrap()
        .unwrap();
    row.try_get_by_index::<i64>(0).unwrap()
}
