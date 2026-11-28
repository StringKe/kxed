use crate::recipients::bare_user;
use crate::support::{manual, seaorm, sqlite, until_async, user, FakePush, Paid};
use kxed_core::plugin::AppState;
use kxed_core::push_spi::{InstalledUserPush, UserNotice, UserPush, UserPushFuture};
use kxed_core::testing::PluginHarness;
use kxed_core::{GuardName, Uid};
use kxed_plugins::notify::{
    AppCtxNotify, NotifyPlugin, NotifyStore, Recipient, NOTIFICATIONS_TABLE, OUTBOX_TABLE,
};
use kxed_plugins::seaorm::sea_orm::{Database, DatabaseConnection};
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;

const DATABASE: &str = "KXED_TEST_NOTIFY_RECIPIENT_DATABASE";
const ROLE: &str = "KXED_TEST_NOTIFY_RECIPIENT_ROLE";
const RESULT: &str = "KXED_TEST_NOTIFY_RECIPIENT_RESULT";
const LOG: &str = "KXED_TEST_NOTIFY_RECIPIENT_LOG";

struct PushLog(PathBuf);

impl UserPush for PushLog {
    fn push(&self, _state: &AppState, uid: Uid, notice: UserNotice) -> UserPushFuture {
        let record = json!({"uid": String::from_utf8_lossy(&uid.0), "id": notice.id});
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(&self.0)
            .unwrap();
        file.write_all(format!("{record}\n").as_bytes()).unwrap();
        Box::pin(std::future::ready(Ok(true)))
    }
}

fn report(path: &Path, body: Value) {
    let pending = path.with_extension("pending");
    std::fs::write(&pending, serde_json::to_vec(&body).unwrap()).unwrap();
    std::fs::rename(pending, path).unwrap();
}

fn read_report(path: &Path) -> Option<Value> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(error) => panic!("reading {}: {error}", path.display()),
    };
    Some(serde_json::from_slice(&bytes).unwrap())
}

fn pushes(path: &Path) -> Vec<Value> {
    match std::fs::read_to_string(path) {
        Ok(log) => log
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => panic!("reading {}: {error}", path.display()),
    }
}

async fn write_bare_user(db: &DatabaseConnection, seq: u32, result: &Path) {
    for table in [NOTIFICATIONS_TABLE, OUTBOX_TABLE] {
        bare_user(db, table, seq).await;
    }
    report(result, json!({"seq": seq, "pid": std::process::id()}));
}

// 独立子进程模拟写入种类为 user、id 为裸 subject 的无 guard 前缀收件人记录。
#[tokio::test]
#[ignore = "child process entry of bare_user_writer_and_relay_share_sqlite"]
async fn worker_entry() {
    let url = std::env::var(DATABASE).expect("recipient process parent sets database");
    let role = std::env::var(ROLE).expect("recipient process parent sets role");
    let result =
        PathBuf::from(std::env::var(RESULT).expect("recipient process parent sets result"));
    match role.as_str() {
        "bare-writer" => {
            let db = Database::connect(url.as_str()).await.unwrap();
            write_bare_user(&db, 101, &result).await;
            let mut line = String::new();
            std::io::stdin().lock().read_line(&mut line).unwrap();
            assert_eq!(line.trim(), "write-late");
            write_bare_user(&db, 102, &result).await;
            line.clear();
            std::io::stdin().lock().read_line(&mut line).unwrap();
            assert_eq!(line.trim(), "stop");
            db.close().await.unwrap();
        }
        "relay" => {
            let log = PathBuf::from(std::env::var(LOG).expect("relay parent sets log"));
            let _running = PluginHarness::new()
                .config_override("database.url", url.as_str())
                .config_override("notify.poll_interval", "10ms")
                .config_override("notify.max_backoff", "20ms")
                .state(InstalledUserPush::new(Arc::new(PushLog(log))))
                .plugin(seaorm())
                .plugin(NotifyPlugin::new())
                .boot()
                .await
                .unwrap();
            report(&result, json!({"pid": std::process::id()}));
            std::future::pending::<()>().await;
        }
        "convert" => {
            let mut running = manual(&url, &FakePush::new()).await;
            let store = running.require_state::<NotifyStore>().unwrap();
            let changed = store
                .update_legacy_recipients(&GuardName::new("user").unwrap(), 100)
                .await;
            assert_eq!(changed.interrupted, None);
            assert!(!changed.more);
            report(
                &result,
                json!({"updated": changed.updated, "pid": std::process::id()}),
            );
            drop(store);
            running.shutdown().await.unwrap();
        }
        _ => panic!("unknown recipient process role {role}"),
    }
}

struct Process(Child);

impl Process {
    fn spawn(url: &str, role: &str, result: &Path, log: &Path) -> Self {
        Self(
            Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "recipient_processes::worker_entry",
                    "--ignored",
                    "--nocapture",
                ])
                .env(DATABASE, url)
                .env(ROLE, role)
                .env(RESULT, result)
                .env(LOG, log)
                .stdin(Stdio::piped())
                .spawn()
                .unwrap(),
        )
    }

    fn send(&mut self, command: &str) {
        self.0
            .stdin
            .as_mut()
            .unwrap()
            .write_all(format!("{command}\n").as_bytes())
            .unwrap();
    }

    fn assert_alive(&mut self) {
        assert!(
            self.0.try_wait().unwrap().is_none(),
            "child {} exited early",
            self.0.id()
        );
    }

    async fn finish(&mut self) {
        until_async("recipient worker to exit", async || {
            match self.0.try_wait().unwrap() {
                Some(status) => {
                    assert!(status.success(), "recipient worker: {status}");
                    true
                }
                None => false,
            }
        })
        .await;
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

async fn converted(url: &str, result: &Path, log: &Path, expected: u64) {
    let mut process = Process::spawn(url, "convert", result, log);
    process.finish().await;
    let result = read_report(result).expect("converter reports after success");
    assert_eq!(result["updated"], expected);
    assert_ne!(result["pid"], std::process::id());
}

async fn quarantined(store: &NotifyStore, id: &str) {
    until_async("bare-user push to be quarantined by relay", async || {
        store
            .dead_letters(None, None, 10)
            .await
            .unwrap()
            .iter()
            .any(|letter| {
                letter.notification_id == id
                    && letter.recipient.kind() == "user"
                    && letter.recipient.id() == "42"
                    && letter.reason.contains("notify recipient update")
            })
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bare_user_writer_and_relay_share_sqlite() {
    let db = sqlite();
    let files = tempfile::tempdir().unwrap();
    let log = files.path().join("push.jsonl");
    let writer_result = files.path().join("writer.json");
    let relay_result = files.path().join("relay.json");
    let mut running = manual(&db.url, &FakePush::new()).await;
    let store = running.require_state::<NotifyStore>().unwrap();
    let ctx = running.app().clone();
    let mut relay = Process::spawn(&db.url, "relay", &relay_result, &log);
    until_async("relay readiness", async || {
        relay.assert_alive();
        read_report(&relay_result).is_some()
    })
    .await;
    let mut writer = Process::spawn(&db.url, "bare-writer", &writer_result, &log);
    assert_ne!(writer.0.id(), relay.0.id());
    assert_ne!(relay.0.id(), std::process::id());
    until_async("bare-user initial write", async || {
        writer.assert_alive();
        read_report(&writer_result).is_some_and(|result| result["seq"] == 101)
    })
    .await;

    let current = store.notify(&user("42"), Paid::both(201)).await.unwrap();
    let staff = Recipient::user_of(GuardName::new("staff").unwrap(), "42");
    let other_guard = store.notify(&staff, Paid::both(202)).await.unwrap();
    quarantined(&store, "bare101").await;
    assert_eq!(
        ctx.notifications(user("42")).unread_count().await.unwrap(),
        1
    );
    assert_eq!(ctx.notifications(&staff).unread_count().await.unwrap(), 1);
    assert!(pushes(&log).iter().all(|entry| entry["id"] != "bare101"));

    converted(&db.url, &files.path().join("convert-first.json"), &log, 2).await;
    converted(&db.url, &files.path().join("convert-again.json"), &log, 0).await;
    assert_eq!(
        ctx.notifications(user("42")).unread_count().await.unwrap(),
        2
    );
    let replay = store.replay_dead_letters(None, None, 10).await;
    assert_eq!(replay.replayed, 1);
    assert_eq!(replay.interrupted, None);

    writer.assert_alive();
    relay.assert_alive();
    writer.send("write-late");
    until_async("bare-user late write", async || {
        writer.assert_alive();
        read_report(&writer_result).is_some_and(|result| result["seq"] == 102)
    })
    .await;
    quarantined(&store, "bare102").await;
    converted(&db.url, &files.path().join("convert-late.json"), &log, 2).await;
    converted(&db.url, &files.path().join("convert-final.json"), &log, 0).await;
    let replay = store.replay_dead_letters(None, None, 10).await;
    assert_eq!(replay.replayed, 1);
    assert_eq!(replay.interrupted, None);

    until_async("relay to settle all mixed-format deliveries", async || {
        relay.assert_alive();
        let status = store.status().await.unwrap();
        status
            .iter()
            .all(|channel| channel.pending == 0 && channel.dead_letters == 0)
    })
    .await;
    let records = pushes(&log);
    for (id, uid) in [
        (current.id.as_str(), "user:42"),
        (other_guard.id.as_str(), "staff:42"),
        ("bare101", "user:42"),
        ("bare102", "user:42"),
    ] {
        assert!(
            records
                .iter()
                .any(|entry| entry["id"] == id && entry["uid"] == uid),
            "missing {id} for {uid}: {records:?}"
        );
    }
    assert!(
        records.iter().all(|entry| {
            if entry["id"] == other_guard.id {
                entry["uid"] == "staff:42"
            } else {
                entry["uid"] == "user:42"
            }
        }),
        "no bare subject, double prefix or cross-guard delivery: {records:?}"
    );
    assert_eq!(
        ctx.notifications(user("42")).unread_count().await.unwrap(),
        3
    );
    assert_eq!(ctx.notifications(&staff).unread_count().await.unwrap(), 1);
    writer.send("stop");
    writer.finish().await;
    drop((writer, relay, store));
    running.shutdown().await.unwrap();
}
