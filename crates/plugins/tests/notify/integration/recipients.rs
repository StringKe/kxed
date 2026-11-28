//! 种类为 `user`、id 为裸 subject 的无 guard 前缀收件人记录：不按裸 subject 推送而记入死信，`notify recipient update` 将三张表中的记录规整为 `Recipient::user_of(guard, subject)`，重跑仅处理剩余的 `user` 记录。

use crate::commands::{args, run};
use crate::support::{manual, sqlite, user, FakePush};
use kxed_core::GuardName;
use kxed_plugins::notify::{
    AppCtxNotify, NotifyRelay, NotifyStore, RecipientUpdate, DEAD_LETTER_TABLE,
    NOTIFICATIONS_TABLE, OUTBOX_TABLE,
};
use kxed_plugins::seaorm::sea_orm::{
    ConnectionTrait, Database, DatabaseBackend, DatabaseConnection, DatabaseTransaction, Statement,
    TransactionTrait,
};
use serde_json::json;

/// 无 guard 前缀的一行：种类 `user`，id 为裸 subject。
pub(crate) async fn bare_user(db: &DatabaseConnection, table: &str, seq: u32) {
    bare_user_for(db, table, seq, "42").await;
}

/// 同一行，subject 由调用方给出。
pub(crate) async fn bare_user_for(db: &DatabaseConnection, table: &str, seq: u32, subject: &str) {
    let sql = match table {
        NOTIFICATIONS_TABLE => format!(
            "INSERT INTO {table} (id, recipient_kind, recipient_id, name, body, created_at) \
             VALUES ('bare{seq}', 'user', '{subject}', 'invoice_paid', '{{\"invoice\":{seq}}}', {seq})"
        ),
        OUTBOX_TABLE => format!(
            "INSERT INTO {table} (notification_id, channel, recipient_kind, recipient_id, name, body, created_at) \
             VALUES ('bare{seq}', 'push', 'user', '{subject}', 'invoice_paid', '{{}}', {seq})"
        ),
        _ => format!(
            "INSERT INTO {table} (outbox_id, notification_id, channel, recipient_kind, recipient_id, name, body, \
             reason, attempts, failed_at) VALUES ({seq}, 'bare{seq}', 'push', 'user', '{subject}', 'invoice_paid', '{{}}', \
             'encode', 1, {seq})"
        ),
    };
    db.execute_unprepared(&sql).await.unwrap();
}

/// 多 guard 应用里裸 subject 会推到别的 guard 的同名连接：`user` 记录不推送而记入死信，规整后重放才按 `user:42` 推出。
#[tokio::test]
async fn a_bare_user_push_row_is_never_pushed_to_a_bare_subject() {
    let db = sqlite();
    let push = FakePush::new();
    let mut running = manual(&db.url, &push).await;
    let store = running.require_state::<NotifyStore>().unwrap();
    let relay = running.require_state::<NotifyRelay>().unwrap();
    let connection = running.require_state::<DatabaseConnection>().unwrap();
    bare_user(&connection, OUTBOX_TABLE, 1).await;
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
async fn bare_user_rows_are_rewritten_once_and_a_rerun_picks_up_late_ones() {
    let db = sqlite();
    let push = FakePush::new();
    let mut running = manual(&db.url, &push).await;
    let ctx = running.app().clone();
    let store = running.require_state::<NotifyStore>().unwrap();
    let relay = running.require_state::<NotifyRelay>().unwrap();
    let connection = running.require_state::<DatabaseConnection>().unwrap();
    let guard = GuardName::new("user").unwrap();

    for table in [NOTIFICATIONS_TABLE, OUTBOX_TABLE, DEAD_LETTER_TABLE] {
        bare_user(&connection, table, 2).await;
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

    // 已规整记录种类变为 identity，重跑不会写成 `user:user:42`，仅处理后续新增的 `user` 记录。
    let update = ["notify", "recipient", "update"];
    let again = run(&ctx, &update, &args(&[("guard", "user")]))
        .await
        .unwrap();
    assert_eq!(again.to_json(), json!({ "updated": 0, "more": false }));
    bare_user(&connection, NOTIFICATIONS_TABLE, 3).await;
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

#[tokio::test]
async fn an_update_interrupted_by_the_store_reports_its_progress_and_a_rerun_converges() {
    let db = sqlite();
    interrupted_update_on(&db.url).await;
}

/// 注入「outbox 里 recipient_id 为 `refused` 的那一行改写失败」的故障：SQLite、PostgreSQL 与 MySQL 用 trigger 拒绝写入，TiDB 不支持 trigger，改由另一个事务锁住这一行，改写等到 `innodb_lock_wait_timeout` 后失败。
enum Fault {
    Trigger { drop: Vec<String> },
    RowLock(DatabaseTransaction),
}

/// 缩短后的全局锁等待期限在用例中途失败时也要还原，否则共享 TiDB 上之后的轮次都只等 2s。
struct LockWait {
    url: String,
    original: String,
}

impl Drop for LockWait {
    fn drop(&mut self) {
        let (url, original) = (self.url.clone(), self.original.clone());
        let restored = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async {
                let admin = Database::connect(url.as_str()).await.unwrap();
                admin
                    .execute_unprepared(&format!(
                        "SET GLOBAL innodb_lock_wait_timeout = {original}"
                    ))
                    .await
                    .unwrap();
            });
        })
        .join();
        if restored.is_err() {
            eprintln!("restoring innodb_lock_wait_timeout failed");
        }
    }
}

const REFUSE: &str = "refuse_rewrite";

async fn scalar(db: &DatabaseConnection, sql: &str) -> String {
    let statement = Statement::from_string(db.get_database_backend(), sql);
    let row = db.query_one_raw(statement).await.unwrap().unwrap();
    row.try_get_by_index::<String>(0).unwrap()
}

/// TiDB 上把锁等待期限缩到 2s 并返回原值；改写新开的连接才取这个值，所以要在服务启动之前调用。
async fn shorten_lock_wait(admin: &DatabaseConnection, url: &str) -> Option<LockWait> {
    if admin.get_database_backend() != DatabaseBackend::MySql
        || !scalar(admin, "SELECT VERSION()").await.contains("TiDB")
    {
        return None;
    }
    let original = scalar(
        admin,
        "SELECT CAST(@@global.innodb_lock_wait_timeout AS CHAR)",
    )
    .await;
    let guard = LockWait {
        url: url.to_owned(),
        original,
    };
    admin
        .execute_unprepared("SET GLOBAL innodb_lock_wait_timeout = 2")
        .await
        .unwrap();
    Some(guard)
}

async fn inject(admin: &DatabaseConnection, url: &str, lock_wait: bool) -> Fault {
    let target = OUTBOX_TABLE;
    let statements: Vec<String> = match admin.get_database_backend() {
        DatabaseBackend::Sqlite => vec![format!(
            "CREATE TRIGGER {REFUSE} BEFORE UPDATE ON {target} WHEN OLD.recipient_id = 'refused' \
             BEGIN SELECT RAISE(ABORT, 'injected failure'); END"
        )],
        DatabaseBackend::Postgres => vec![
            "CREATE OR REPLACE FUNCTION kxed_refuse_rewrite() RETURNS trigger LANGUAGE plpgsql AS $$ \
             BEGIN IF OLD.recipient_id = 'refused' THEN RAISE EXCEPTION 'injected failure'; END IF; RETURN NEW; END $$"
                .to_owned(),
            format!("CREATE TRIGGER {REFUSE} BEFORE UPDATE ON {target} FOR EACH ROW EXECUTE FUNCTION kxed_refuse_rewrite()"),
        ],
        DatabaseBackend::MySql if !lock_wait => vec![format!(
            "CREATE TRIGGER {REFUSE} BEFORE UPDATE ON {target} FOR EACH ROW BEGIN \
             IF OLD.recipient_id = 'refused' THEN SIGNAL SQLSTATE '45000' SET MESSAGE_TEXT = 'injected failure'; END IF; END"
        )],
        DatabaseBackend::MySql => return lock_row(url).await,
        other => panic!("unsupported backend {other:?}"),
    };
    for statement in &statements {
        admin.execute_unprepared(statement).await.unwrap();
    }
    let drop = match admin.get_database_backend() {
        DatabaseBackend::Postgres => vec![
            format!("DROP TRIGGER {REFUSE} ON {target}"),
            "DROP FUNCTION kxed_refuse_rewrite()".to_owned(),
        ],
        _ => vec![format!("DROP TRIGGER {REFUSE}")],
    };
    Fault::Trigger { drop }
}

async fn lock_row(url: &str) -> Fault {
    let holder = Database::connect(url).await.unwrap();
    let held = holder.begin().await.unwrap();
    held.execute_unprepared(&format!(
        "SELECT id FROM {OUTBOX_TABLE} WHERE recipient_id = 'refused' FOR UPDATE"
    ))
    .await
    .unwrap();
    Fault::RowLock(held)
}

async fn lift(fault: Fault, admin: &DatabaseConnection) {
    match fault {
        Fault::Trigger { drop } => {
            for statement in drop {
                admin.execute_unprepared(&statement).await.unwrap();
            }
        }
        Fault::RowLock(held) => held.rollback().await.unwrap(),
    }
}

/// 一批改写中途被存储错误打断：此前提交的批次计入 `updated`，命令先输出条数再按错误退出，出错的那一批整批回滚；故障排除后重跑把剩余的 `user` 记录改完，再跑没有剩余。`url` 指向的库里通知的三张表必须是空的。
pub(crate) async fn interrupted_update_on(url: &str) {
    let admin = Database::connect(url).await.unwrap();
    let lock_wait = shorten_lock_wait(&admin, url).await;
    let push = FakePush::new();
    let mut running = manual(url, &push).await;
    let ctx = running.app().clone();
    let store = running.require_state::<NotifyStore>().unwrap();
    let connection = running.require_state::<DatabaseConnection>().unwrap();
    let guard = GuardName::new("user").unwrap();
    bare_user(&connection, NOTIFICATIONS_TABLE, 1).await;
    bare_user(&connection, NOTIFICATIONS_TABLE, 2).await;
    bare_user(&connection, OUTBOX_TABLE, 3).await;
    connection
        .execute_unprepared(&format!(
            "INSERT INTO {OUTBOX_TABLE} (notification_id, channel, recipient_kind, recipient_id, name, body, created_at) \
             VALUES ('bare4', 'push', 'user', 'refused', 'invoice_paid', '{{}}', 4)"
        ))
        .await
        .unwrap();
    let fault = inject(&admin, url, lock_wait.is_some()).await;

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
    assert_eq!(bare_users_left(&connection, OUTBOX_TABLE).await, 2);
    let inbox = ctx.notifications(user("42"));
    assert_eq!(inbox.unread_count().await.unwrap(), 2);

    let stuck = store.update_legacy_recipients(&guard, 10).await;
    assert_eq!((stuck.updated, stuck.more), (0, false));
    assert!(stuck.interrupted.is_some(), "{stuck:?}");
    lift(fault, &admin).await;
    let rest = store.update_legacy_recipients(&guard, 10).await;
    assert_eq!(
        rest,
        RecipientUpdate {
            updated: 2,
            ..RecipientUpdate::default()
        }
    );
    assert_eq!(bare_users_left(&connection, OUTBOX_TABLE).await, 0);
    let again = store.update_legacy_recipients(&guard, 10).await;
    assert_eq!(again, RecipientUpdate::default());
    drop((store, connection));
    running.shutdown().await.unwrap();
}

async fn bare_users_left(db: &DatabaseConnection, table: &str) -> i64 {
    let sql = format!("SELECT COUNT(*) FROM {table} WHERE recipient_kind = 'user'");
    let row = db
        .query_one_raw(Statement::from_string(db.get_database_backend(), sql))
        .await
        .unwrap()
        .unwrap();
    row.try_get_by_index::<i64>(0).unwrap()
}
