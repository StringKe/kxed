use super::outbox_ordering::{BASE_MS, LEASE_MS, WAIT_LIMIT, make_record};
use super::sqlite_db;
use crate::domain_events::config::DomainEventsConfig;
use crate::domain_events::error::DomainEventError;
use crate::domain_events::relay::OutboxRelay;
use crate::domain_events::store::{SqlDomainEventStore, insert_outbox_batch_in_tx_with_table};
use crate::domain_events::transport::DomainEventTransport;
use crate::domain_events::types::{DomainEventEnvelope, NewOutboxRecord};
use futures_util::future::BoxFuture;
use sea_orm::{Database, TransactionTrait};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::Notify;

const POLL_STEP: Duration = Duration::from_millis(10);
const CHILD_TEST_FILTER: &str = "domain_events::tests::outbox_ordering_processes::two_processes_preserve_same_key_order_and_sigkill_takeover";

#[tokio::test]
async fn sqlite_same_key_500_events_drains_in_batches_with_metrics() {
    let mut db = sqlite_db().await;
    let store_setup = SqlDomainEventStore::new(db.clone());
    let records: Vec<NewOutboxRecord> = (0..500)
        .map(|i| make_record(&format!("evt-{i:04}"), "order-hot", 5))
        .collect();
    let tx = db.begin().await.unwrap();
    insert_outbox_batch_in_tx_with_table(&tx, &store_setup.tables().outbox, &records)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let query_count = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&query_count);
    db.set_metric_callback(move |_info| {
        counter.fetch_add(1, Ordering::Relaxed);
    });

    let store = Arc::new(SqlDomainEventStore::new(db));
    let transport = Arc::new(super::MockTransport::new(0));
    let cfg = Arc::new(DomainEventsConfig {
        batch_size: 64,
        lease_duration: Duration::from_millis(LEASE_MS as u64),
        ..Default::default()
    });
    let relay = OutboxRelay::new(
        store,
        Arc::clone(&transport) as Arc<dyn DomainEventTransport>,
        cfg,
        "relay-500".to_owned(),
        Arc::new(Notify::new()),
    );

    let started = Instant::now();
    let mut rounds = 0_usize;
    let mut total_sent = 0_u64;
    while total_sent < 500 {
        let rep = relay.drain_once_at(BASE_MS + rounds as i64).await.unwrap();
        assert!(rep.sent > 0, "must make progress on round {rounds}");
        total_sent += rep.sent;
        rounds += 1;
    }
    let elapsed_ms = started.elapsed().as_millis();
    let queries = query_count.load(Ordering::Relaxed);
    eprintln!(
        "same_key_500_benchmark: rounds={rounds} sent={total_sent} queries={queries} elapsed_ms={elapsed_ms}"
    );

    assert_eq!(
        rounds, 8,
        "500 events with batch_size=64 must finish in 8 rounds"
    );
    let delivered: Vec<String> = transport
        .delivered()
        .into_iter()
        .map(|e| e.event_id)
        .collect();
    let expected: Vec<String> = (0..500).map(|i| format!("evt-{i:04}")).collect();
    assert_eq!(delivered, expected);
}

#[test]
fn snowflake_id_remains_strictly_increasing_across_clock_rollback() {
    use kxed_utils::id::{DEFAULT_EPOCH_MS, SnowflakeConfig, SnowflakeGenerator};
    use std::sync::atomic::AtomicU64;

    let clock_ms = Arc::new(AtomicU64::new(DEFAULT_EPOCH_MS + 100_000));
    let clock_ref = Arc::clone(&clock_ms);
    let generator = SnowflakeGenerator::with_clock(SnowflakeConfig::new(7).unwrap(), move || {
        clock_ref.load(Ordering::SeqCst)
    })
    .unwrap();

    let id1 = generator.next_id_i64();
    // 小幅时钟回拨（3ms）
    clock_ms.fetch_sub(3, Ordering::SeqCst);
    let id2 = generator.next_id_i64();
    // 大幅时钟回拨（60_000ms）
    clock_ms.fetch_sub(60_000, Ordering::SeqCst);
    let id3 = generator.next_id_i64();
    let id4 = generator.next_id_i64();

    assert!(
        id1 < id2 && id2 < id3 && id3 < id4,
        "ids must stay strictly increasing: {id1}, {id2}, {id3}, {id4}"
    );
}

#[tokio::test]
async fn late_smaller_id_after_sent_larger_id_is_delivered_without_stalling() {
    use sea_orm::ConnectionTrait;

    let db = sqlite_db().await;
    db.execute_unprepared(&format!(
        "INSERT INTO kxed_domain_outbox (\
            id, event_id, source_service, event_name, schema_version, idempotency_key, \
            partition_key, entity_key, payload_json, occurred_at_ms, source_updated_at_ms, \
            status, attempts, max_attempts, next_attempt_at_ms, lease_owner, lease_until_ms, \
            last_error, created_at_ms, sent_at_ms, request_id, traceparent\
        ) VALUES (200, 'big', 'shop', 'order.changed', 1, 'big', 'order-late', NULL, '{{}}', {BASE_MS}, {BASE_MS}, 'pending', 0, 5, {BASE_MS}, NULL, 0, NULL, {BASE_MS}, NULL, NULL, NULL)"
    ))
    .await
    .unwrap();

    let store = Arc::new(SqlDomainEventStore::new(db.clone()));
    let transport = Arc::new(super::MockTransport::new(0));
    let relay = OutboxRelay::new(
        store,
        Arc::clone(&transport) as Arc<dyn DomainEventTransport>,
        Arc::new(DomainEventsConfig::default()),
        "relay-late".to_owned(),
        Arc::new(Notify::new()),
    );

    let r1 = relay.drain_once_at(BASE_MS).await.unwrap();
    assert_eq!(r1.sent, 1);

    // 模拟跨实例晚提交但 Snowflake id 更小的事件落库：必须照常投递，不卡住也不丢。
    db.execute_unprepared(&format!(
        "INSERT INTO kxed_domain_outbox (\
            id, event_id, source_service, event_name, schema_version, idempotency_key, \
            partition_key, entity_key, payload_json, occurred_at_ms, source_updated_at_ms, \
            status, attempts, max_attempts, next_attempt_at_ms, lease_owner, lease_until_ms, \
            last_error, created_at_ms, sent_at_ms, request_id, traceparent\
        ) VALUES (100, 'late-small', 'shop', 'order.changed', 1, 'late-small', 'order-late', NULL, '{{}}', {BASE_MS}, {BASE_MS}, 'pending', 0, 5, {BASE_MS}, NULL, 0, NULL, {BASE_MS}, NULL, NULL, NULL)"
    ))
    .await
    .unwrap();

    let r2 = relay.drain_once_at(BASE_MS + 1).await.unwrap();
    assert_eq!(r2.sent, 1);
    let delivered: Vec<String> = transport
        .delivered()
        .into_iter()
        .map(|e| e.event_id)
        .collect();
    assert_eq!(delivered, vec!["big".to_owned(), "late-small".to_owned()]);
}

/// 独立文件 SQLite 上的两进程并发保序与强杀接手测试（主测试启动两个子进程）。
#[tokio::test]
async fn two_processes_preserve_same_key_order_and_sigkill_takeover() {
    if let Ok(role) = std::env::var("KXED_TEST_DE_CHILD_ROLE") {
        run_child_process(&role).await;
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("outbox.sqlite");
    let db_url = format!("sqlite://{}?mode=rwc", db_path.display());

    // 场景 1：两进程同时拉取同键 order-7（one、two）与其他键 order-8（other-1）。
    // 进程 A 领走 one 并在投递回调里阻塞，进程 B 在 A 完成前运行：
    // B 必须放行 other-1 且绝不越过 two；放行 A 后再跑 B 才送出 two。
    {
        let db = Database::connect(&db_url).await.unwrap();
        let store = SqlDomainEventStore::new(db.clone())
            .with_table_prefix("mp_order")
            .unwrap();
        store.migrate_tables().await.unwrap();
        let tx = db.begin().await.unwrap();
        insert_outbox_batch_in_tx_with_table(
            &tx,
            &store.tables().outbox,
            &[
                make_record("one", "order-7", 5),
                make_record("two", "order-7", 5),
                make_record("other-1", "order-8", 5),
            ],
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }

    let entered_a = dir.path().join("entered_a");
    let release_a = dir.path().join("release_a");
    let effect_log = dir.path().join("effects_order.log");
    let exe = std::env::current_exe().unwrap();

    let mut child_a = std::process::Command::new(&exe)
        .args(["--exact", CHILD_TEST_FILTER, "--nocapture"])
        .env("KXED_TEST_DE_CHILD_ROLE", "order_a")
        .env("KXED_TEST_DE_CHILD_DB_URL", &db_url)
        .env("KXED_TEST_DE_CHILD_PREFIX", "mp_order")
        .env("KXED_TEST_DE_CHILD_ENTERED", &entered_a)
        .env("KXED_TEST_DE_CHILD_RELEASE", &release_a)
        .env("KXED_TEST_DE_CHILD_LOG", &effect_log)
        .spawn()
        .unwrap();

    wait_for_file(&entered_a, WAIT_LIMIT).await;

    let status_b1 = std::process::Command::new(&exe)
        .args(["--exact", CHILD_TEST_FILTER, "--nocapture"])
        .env("KXED_TEST_DE_CHILD_ROLE", "order_b1")
        .env("KXED_TEST_DE_CHILD_DB_URL", &db_url)
        .env("KXED_TEST_DE_CHILD_PREFIX", "mp_order")
        .env("KXED_TEST_DE_CHILD_LOG", &effect_log)
        .status()
        .unwrap();
    assert!(status_b1.success());

    let mid_effects = read_lines(&effect_log);
    assert_eq!(
        mid_effects,
        vec!["B:other-1".to_owned()],
        "process B must deliver other-1 but never bypass A's leased one"
    );

    std::fs::write(&release_a, b"go").unwrap();
    assert!(child_a.wait().unwrap().success());

    let status_b2 = std::process::Command::new(&exe)
        .args(["--exact", CHILD_TEST_FILTER, "--nocapture"])
        .env("KXED_TEST_DE_CHILD_ROLE", "order_b2")
        .env("KXED_TEST_DE_CHILD_DB_URL", &db_url)
        .env("KXED_TEST_DE_CHILD_PREFIX", "mp_order")
        .env("KXED_TEST_DE_CHILD_LOG", &effect_log)
        .status()
        .unwrap();
    assert!(status_b2.success());

    let final_effects = read_lines(&effect_log);
    assert_eq!(
        final_effects,
        vec![
            "B:other-1".to_owned(),
            "A:one".to_owned(),
            "B:two".to_owned()
        ]
    );

    // 场景 2：强杀接手（SIGKILL）。进程 A 领走 one 后在确认前被强杀；
    // 租约到期前 B 不能越过 two；租约到期后 B 接手 one 并按序送出 one、two。
    {
        let db = Database::connect(&db_url).await.unwrap();
        let store = SqlDomainEventStore::new(db.clone())
            .with_table_prefix("mp_kill")
            .unwrap();
        store.migrate_tables().await.unwrap();
        let tx = db.begin().await.unwrap();
        insert_outbox_batch_in_tx_with_table(
            &tx,
            &store.tables().outbox,
            &[
                make_record("one", "order-9", 5),
                make_record("two", "order-9", 5),
            ],
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }

    let entered_kill = dir.path().join("entered_kill");
    let release_kill = dir.path().join("release_kill");
    let kill_log = dir.path().join("effects_kill.log");

    let mut child_kill = std::process::Command::new(&exe)
        .args(["--exact", CHILD_TEST_FILTER, "--nocapture"])
        .env("KXED_TEST_DE_CHILD_ROLE", "kill_a")
        .env("KXED_TEST_DE_CHILD_DB_URL", &db_url)
        .env("KXED_TEST_DE_CHILD_PREFIX", "mp_kill")
        .env("KXED_TEST_DE_CHILD_ENTERED", &entered_kill)
        .env("KXED_TEST_DE_CHILD_RELEASE", &release_kill)
        .env("KXED_TEST_DE_CHILD_LOG", &kill_log)
        .spawn()
        .unwrap();

    wait_for_file(&entered_kill, WAIT_LIMIT).await;
    child_kill.kill().unwrap();
    let _ = child_kill.wait().unwrap();

    let status_before = std::process::Command::new(&exe)
        .args(["--exact", CHILD_TEST_FILTER, "--nocapture"])
        .env("KXED_TEST_DE_CHILD_ROLE", "kill_b_before_expiry")
        .env("KXED_TEST_DE_CHILD_DB_URL", &db_url)
        .env("KXED_TEST_DE_CHILD_PREFIX", "mp_kill")
        .env("KXED_TEST_DE_CHILD_LOG", &kill_log)
        .status()
        .unwrap();
    assert!(status_before.success());
    assert!(
        read_lines(&kill_log).is_empty(),
        "before lease expiry, two must not bypass killed owner's one"
    );

    let status_after = std::process::Command::new(&exe)
        .args(["--exact", CHILD_TEST_FILTER, "--nocapture"])
        .env("KXED_TEST_DE_CHILD_ROLE", "kill_b_after_expiry")
        .env("KXED_TEST_DE_CHILD_DB_URL", &db_url)
        .env("KXED_TEST_DE_CHILD_PREFIX", "mp_kill")
        .env("KXED_TEST_DE_CHILD_LOG", &kill_log)
        .status()
        .unwrap();
    assert!(status_after.success());
    assert_eq!(
        read_lines(&kill_log),
        vec!["B:one".to_owned(), "B:two".to_owned()]
    );
}

async fn run_child_process(role: &str) {
    let db_url = std::env::var("KXED_TEST_DE_CHILD_DB_URL").unwrap();
    let prefix = std::env::var("KXED_TEST_DE_CHILD_PREFIX").unwrap();
    let log_path = std::env::var("KXED_TEST_DE_CHILD_LOG").unwrap();
    let db = Database::connect(&db_url).await.unwrap();
    let store = Arc::new(
        SqlDomainEventStore::new(db)
            .with_table_prefix(&prefix)
            .unwrap(),
    );

    struct FileLogTransport {
        who: String,
        log_path: String,
        entered: Option<String>,
        release: Option<String>,
    }

    impl DomainEventTransport for FileLogTransport {
        fn deliver<'a>(
            &'a self,
            envelope: &'a DomainEventEnvelope,
        ) -> BoxFuture<'a, Result<(), DomainEventError>> {
            Box::pin(async move {
                if let (Some(entered), Some(release)) = (&self.entered, &self.release)
                    && envelope.event_id == "one"
                {
                    std::fs::write(entered, b"in").unwrap();
                    wait_for_file(std::path::Path::new(release), WAIT_LIMIT).await;
                }
                use std::io::Write as _;
                let mut file = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&self.log_path)
                    .unwrap();
                writeln!(file, "{}:{}", self.who, envelope.event_id).unwrap();
                Ok(())
            })
        }
    }

    let (who, batch_size, now_ms, entered, release) = match role {
        "order_a" | "kill_a" => (
            "A",
            1,
            BASE_MS,
            Some(std::env::var("KXED_TEST_DE_CHILD_ENTERED").unwrap()),
            Some(std::env::var("KXED_TEST_DE_CHILD_RELEASE").unwrap()),
        ),
        "order_b1" => ("B", 4, BASE_MS + 1, None, None),
        "order_b2" => ("B", 4, BASE_MS + 2, None, None),
        "kill_b_before_expiry" => ("B", 4, BASE_MS + 1, None, None),
        "kill_b_after_expiry" => ("B", 4, BASE_MS + LEASE_MS + 1, None, None),
        other => panic!("unknown child role: {other}"),
    };

    let transport = Arc::new(FileLogTransport {
        who: who.to_owned(),
        log_path,
        entered,
        release,
    });
    let cfg = Arc::new(DomainEventsConfig {
        batch_size,
        lease_duration: Duration::from_millis(LEASE_MS as u64),
        ..Default::default()
    });
    let relay = OutboxRelay::new(
        store,
        transport,
        cfg,
        role.to_owned(),
        Arc::new(Notify::new()),
    );
    let _ = relay.drain_once_at(now_ms).await.unwrap();
}

async fn wait_for_file(path: &std::path::Path, timeout: Duration) {
    tokio::time::timeout(timeout, async {
        while !path.exists() {
            tokio::time::sleep(POLL_STEP).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {}", path.display()));
}

fn read_lines(path: &std::path::Path) -> Vec<String> {
    if !path.exists() {
        return Vec::new();
    }
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect()
}
