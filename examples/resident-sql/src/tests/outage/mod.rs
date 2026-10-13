//! 存储中断：库停机、冻结与黑洞期间调用在有界时间内以文档化的 503 或 504 结束；故障解除后同一进程不重启即恢复，
//! 恢复后的激活 fence 严格大于故障前，前任 fence 的迟到写入被 CAS 拒绝，确认过的计数不丢也不重复。

mod server;

use super::request;
use crate::store;
use kxed::plugins::seaorm::sea_orm::Database;
use kxed::testing::{geometric_midpoint, EVENT_LIMIT, STORAGE_SETTLE};
use server::{Engine, Server};
use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

/// 取连接的期限短于激活期限：建连被拒或连不上时调用拿到 503，而不是等到激活或调用超时的 504。
const ACQUIRE_TIMEOUT: &str = "500ms";
const ACTIVATE_TIMEOUT: &str = "1s";
const CALL_TIMEOUT: Duration = Duration::from_secs(2);
const WARM: &str = "warm";
const COLD: &str = "cold";
const WARM_CALLS: i64 = 3;

#[derive(Clone, Copy, Debug)]
enum Fault {
    Stop,
    Pause,
    Blackhole,
}

impl Fault {
    fn inject(self, server: &Server) {
        match self {
            Self::Stop => server.stop(),
            Self::Pause => server.pause(),
            Self::Blackhole => server.netfilter("-I"),
        }
    }

    fn heal(self, server: &Server) {
        match self {
            Self::Stop => server.start_again(),
            Self::Pause => server.unpause(),
            Self::Blackhole => server.netfilter("-D"),
        }
    }

    /// 停机时建连被拒，`acquire_timeout` 内拿到 503；池里已断开的连接在执行期报错是 504。冻结与黑洞时连接不报错：
    /// 池里空闲不足 60s 的连接不探活，语句挂到 `call_timeout` 得 504 并留下未决写入，下一次调用让出得 503。
    fn admits(self, status: u16, code: &str) -> bool {
        match self {
            Self::Stop => matches!(
                (status, code),
                (503, "database_unavailable") | (504, "database_connection_lost")
            ),
            Self::Pause | Self::Blackhole => matches!(
                (status, code),
                (503, "database_unavailable")
                    | (503, "counter_write_interrupted")
                    | (504, "resident_timeout")
            ),
        }
    }
}

enum Reply {
    Value(i64),
    Failed(u16, String),
}

/// 故障期间每个 key 的非 200 结局；504 可能已经执行，账本允许恢复后的值多跳这么多。
#[derive(Default)]
struct Tally {
    unknown: i64,
    codes: BTreeSet<String>,
}

impl Tally {
    fn record(&mut self, fault: Fault, key: &str, status: u16, code: String) {
        assert!(
            fault.admits(status, &code),
            "{fault:?}: {key} answered {status} {code:?}, outside the documented outage outcomes"
        );
        if status == 504 {
            self.unknown += 1;
        }
        self.codes.insert(code);
    }
}

/// 有界：每个调用都在 `call_timeout` 与测试守护上限的几何中点之前返回，不随故障时长挂起。
async fn post(address: SocketAddr, key: &str) -> Reply {
    let bound = geometric_midpoint(CALL_TIMEOUT, EVENT_LIMIT);
    let path = format!("/counters/{key}");
    let (status, body) = kxed::tokio::time::timeout(bound, request(address, "POST", &path))
        .await
        .unwrap_or_else(|_| panic!("POST {path} did not answer within {bound:?}"));
    if status == 200 {
        return Reply::Value(body.parse().unwrap());
    }
    let code = kxed::serde_json::from_str::<kxed::serde_json::Value>(&body)
        .ok()
        .and_then(|value| value.get("error")?.as_str().map(str::to_owned))
        .unwrap_or_default();
    Reply::Failed(status, code)
}

/// 故障解除后不重启应用，在 `STORAGE_SETTLE` 内等到第一次成功；期间的失败仍按故障的结局表核对。
async fn recover(address: SocketAddr, key: &str, fault: Fault, tally: &mut Tally) -> i64 {
    let started = Instant::now();
    loop {
        match post(address, key).await {
            Reply::Value(value) => return value,
            Reply::Failed(status, code) => tally.record(fault, key, status, code),
        }
        assert!(
            started.elapsed() < STORAGE_SETTLE,
            "{fault:?}: {key} did not recover without a restart"
        );
        kxed::tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

async fn outage(fault: Fault) {
    let engine = Engine::of_round();
    let server = Server::start(engine);
    let url = server.url();
    server::wait_accepting(&url).await;
    let loader = kxed::testing::config()
        .with_override("database.url", url.as_str())
        .unwrap()
        .with_override("database.acquire_timeout", ACQUIRE_TIMEOUT)
        .unwrap()
        .with_override("residents.activate_timeout", ACTIVATE_TIMEOUT)
        .unwrap()
        .with_override(
            "residents.call_timeout",
            format!("{}s", CALL_TIMEOUT.as_secs()),
        )
        .unwrap();
    let running = crate::app(loader).unwrap().start().await.unwrap();
    let address = running.http_addr();
    for expected in 1..=WARM_CALLS {
        assert!(matches!(post(address, WARM).await, Reply::Value(value) if value == expected));
    }
    let observer = Database::connect(url.as_str()).await.unwrap();
    let (_, before) = store::read(&observer, WARM).await.unwrap().unwrap();
    drop(observer);

    fault.inject(&server);
    let (mut warm, mut cold) = (Tally::default(), Tally::default());
    for _ in 0..3 {
        match post(address, WARM).await {
            Reply::Failed(status, code) => warm.record(fault, WARM, status, code),
            Reply::Value(value) => panic!("{fault:?}: {WARM} answered {value} during the outage"),
        }
    }
    for _ in 0..2 {
        match post(address, COLD).await {
            Reply::Failed(status, code) => cold.record(fault, COLD, status, code),
            Reply::Value(value) => panic!("{fault:?}: {COLD} answered {value} during the outage"),
        }
    }
    let engaged = match fault {
        Fault::Stop => "database_unavailable",
        Fault::Pause | Fault::Blackhole => "counter_write_interrupted",
    };
    assert!(
        warm.codes.contains(engaged),
        "{fault:?}: {WARM} never answered {engaged}: {:?}",
        warm.codes
    );
    fault.heal(&server);

    let recovered = recover(address, WARM, fault, &mut warm).await;
    assert!(
        (WARM_CALLS + 1..=WARM_CALLS + 1 + warm.unknown).contains(&recovered),
        "{fault:?}: {WARM} resumed at {recovered} after {WARM_CALLS} acknowledged and {} unknown increments",
        warm.unknown
    );
    assert_eq!(recover(address, COLD, fault, &mut cold).await, 1);
    let read = request(address, "GET", &format!("/counters/{WARM}")).await;
    assert_eq!(read, (200, recovered.to_string()));

    let observer = Database::connect(url.as_str()).await.unwrap();
    let (value, after) = store::read(&observer, WARM).await.unwrap().unwrap();
    assert_eq!(value, recovered);
    assert!(
        after > before,
        "{fault:?}: the activation after the outage kept fence {after}, not above {before}"
    );
    assert!(
        !store::commit(&observer, WARM, before, 0).await.unwrap(),
        "{fault:?}: a write with the pre-outage fence was accepted after the takeover"
    );
    assert_eq!(
        store::read(&observer, WARM).await.unwrap(),
        Some((recovered, after))
    );
    running.shutdown().await.unwrap();
}

#[kxed::tokio::test(flavor = "multi_thread")]
#[ignore = "requires docker, KXED_TEST_TASK_DATABASE_URL and KXED_TEST_TASK_DATABASE_CONTAINER"]
async fn a_stopped_database_fails_calls_with_503_and_recovers_without_a_restart() {
    outage(Fault::Stop).await;
}

#[kxed::tokio::test(flavor = "multi_thread")]
#[ignore = "requires docker, KXED_TEST_TASK_DATABASE_URL and KXED_TEST_TASK_DATABASE_CONTAINER"]
async fn a_paused_database_bounds_calls_and_fences_out_the_interrupted_write() {
    outage(Fault::Pause).await;
}

#[kxed::tokio::test(flavor = "multi_thread")]
#[ignore = "requires docker, KXED_TEST_TASK_DATABASE_URL, KXED_TEST_TASK_DATABASE_CONTAINER and KXED_TEST_NETFILTER_IMAGE"]
async fn a_blackholed_database_bounds_calls_and_fences_out_the_interrupted_write() {
    outage(Fault::Blackhole).await;
}
