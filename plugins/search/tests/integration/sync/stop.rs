use crate::sync::engine::BatchFault;
use crate::sync::support::{settings, Fixture};
use kxed_core::plugin::PluginStopSignal;
use kxed_core::testing::UNTESTED_LEASE;
use kxed_plugin_seaorm::sea_orm::{
    ConnectionTrait, DatabaseConnection, DbBackend, Statement, TransactionTrait,
};
use kxed_plugin_search::sync::{SyncRelay, SyncSettings, OUTBOX_TABLE};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn connections_in_use(db: &DatabaseConnection) -> usize {
    let (size, idle) = match db.get_database_backend() {
        DbBackend::Sqlite => {
            let pool = db.get_sqlite_connection_pool();
            (pool.size(), pool.num_idle())
        }
        DbBackend::Postgres => {
            let pool = db.get_postgres_connection_pool();
            (pool.size(), pool.num_idle())
        }
        DbBackend::MySql => {
            let pool = db.get_mysql_connection_pool();
            (pool.size(), pool.num_idle())
        }
        other => panic!("{other:?} has no connection pool"),
    };
    (size as usize).saturating_sub(idle)
}

/// 空闲的托管循环先收到 stop、drain 随后才调用 `stop_by`：交还租约以发布的 `release` 为界，不按四分之一租约。
pub async fn an_idle_relay_surrenders_by_a_release_published_after_stop(fixture: &Fixture) {
    // 第一轮在本轮截止放弃卡住的写入后，循环一直退避到 stop，不再开始新的一轮。
    let idle = SyncSettings {
        lease: Duration::from_secs(4),
        poll_interval: UNTESTED_LEASE,
        max_backoff: UNTESTED_LEASE,
        ..settings()
    };
    // 行 1 的请求已发出、保持租约；还没发出的行 2 要交还，交还语句在有行锁的库上同样被持锁事务挡住。
    fixture.engine.limit_batch_docs(1);
    fixture.engine.fail_batches(BatchFault::Hang, 1);
    fixture.insert(1, "one").await;
    fixture.insert(2, "two").await;
    let relay = Arc::new(SyncRelay::new(
        fixture.handle(idle),
        fixture.registry.clone(),
    ));
    let (signal, stop) = PluginStopSignal::new();
    let task = tokio::spawn(relay.clone().run(stop));
    crate::support::until("the round deadline to abandon the hung write", || {
        fixture.engine.abandoned_hangs() == 1
    })
    .await;
    assert!(!task.is_finished());

    let blocker = fixture.db.begin().await.unwrap();
    let lock = format!("UPDATE {OUTBOX_TABLE} SET attempts = attempts");
    blocker
        .execute_raw(Statement::from_string(
            fixture.db.get_database_backend(),
            lock,
        ))
        .await
        .unwrap();
    signal.cancel();
    // 持锁事务占一条连接；交还语句取到第二条时，交还已经开始、正在等待发布的期限。
    crate::support::until("the stopped relay to start its surrender", || {
        connections_in_use(&fixture.db) >= 2
    })
    .await;
    let release = Duration::from_millis(200);
    let now = Instant::now();
    relay.stop_by(now, now + release);
    tokio::time::timeout(crate::support::EVENT_LIMIT, task)
        .await
        .expect("surrender is bounded")
        .unwrap()
        .unwrap();
    let elapsed = now.elapsed();
    blocker.rollback().await.unwrap();
    assert!(
        elapsed < kxed_core::testing::geometric_midpoint(release, idle.lease / 4),
        "surrender waited {elapsed:?} instead of the published release deadline"
    );
}

/// 手动推进的一轮越过本轮截止：未发出的 key 因租约将尽留下租约，托管循环停止时一并交还并退还尝试次数；
/// 请求已发出而超时的 key 仍保持租约到期。
pub async fn a_manual_round_past_its_deadline_is_surrendered_at_stop(fixture: &Fixture) {
    let short = SyncSettings {
        lease: Duration::from_secs(3),
        ..settings()
    };
    fixture.engine.limit_batch_docs(1);
    fixture.engine.fail_batches(BatchFault::Hang, 1);
    fixture.insert(1, "one").await;
    fixture.insert(2, "two").await;
    let relay = Arc::new(SyncRelay::new(
        fixture.handle(short),
        fixture.registry.clone(),
    ));
    let report = relay.run_once().await.unwrap();
    assert_eq!((report.claimed, report.abandoned), (2, 2));
    assert_eq!(fixture.attempts().await, [1, 1]);

    let (signal, stop) = PluginStopSignal::new();
    let task = tokio::spawn(relay.clone().run(stop));
    let now = Instant::now();
    relay.stop_by(now, now + Duration::from_secs(1));
    signal.cancel();
    tokio::time::timeout(crate::support::EVENT_LIMIT, task)
        .await
        .expect("stop is bounded by the release deadline")
        .unwrap()
        .unwrap();
    assert_eq!(fixture.attempts().await, [1, 0]);
    let rescuer = SyncRelay::new(fixture.handle(short), fixture.registry.clone());
    let taken = rescuer.run_once().await.unwrap();
    assert_eq!((taken.claimed, taken.applied), (1, 1));
    assert_eq!(fixture.keys().await, ["2"]);
}
