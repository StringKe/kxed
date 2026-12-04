//! `#[on(E, durable)]` 经持久 Task 投递：事务回滚不留记录，未执行的 `Err` 按退避重试、`Settled` 直接进死信，订阅者可以派生 Task，没有存储的 TaskPlugin 与不能加入事务的存储返回明确错误。多进程场景见 `processes`，带 `.within` 的提交后派发见 `after_commit`，同一组场景在真实库轮次的 Task 存储上见 `backends`。

use kxed::prelude::*;
use std::io::Write as _;
use std::path::{Path as FsPath, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

mod after_commit;
mod backends;
#[cfg(feature = "seaorm-sqlite")]
mod business_database;
mod derived;
mod identity_once;
mod in_process;
mod lossy_store;
mod mixed;
mod payload_limit;
mod processes;
mod task_state;

pub(super) use kxed_core::testing::EVENT_LIMIT;
static LOG: OnceLock<PathBuf> = OnceLock::new();
static MAILER_FAILURES: AtomicU64 = AtomicU64::new(0);
static PARK_LEDGER: AtomicBool = AtomicBool::new(false);

#[event]
pub struct Audited {
    pub n: u64,
}

/// 停住时只记一行 `parked`，之后永不返回：用来让进程在执行中途被杀。
#[on(Audited, durable)]
async fn ledger(event: Audited) -> std::result::Result<(), AppErr> {
    if PARK_LEDGER.load(Ordering::Relaxed) {
        record("parked", event.n);
        std::future::pending::<()>().await;
    }
    record("ledger", event.n);
    Ok(())
}

#[on(Audited, durable)]
async fn mailer(event: Audited) -> std::result::Result<(), AppErr> {
    let mut left = MAILER_FAILURES.load(Ordering::SeqCst);
    let failing = loop {
        let Some(next) = left.checked_sub(1) else {
            break false;
        };
        match MAILER_FAILURES.compare_exchange_weak(left, next, Ordering::SeqCst, Ordering::SeqCst)
        {
            Ok(_) => break true,
            Err(observed) => left = observed,
        }
    };
    if failing {
        record("mailer-failed", event.n);
        return Err(AppErr::new(
            kxed::axum::http::StatusCode::SERVICE_UNAVAILABLE,
            "mailer is down",
        ));
    }
    record("mailer", event.n);
    Ok(())
}

pub(super) fn record(kind: &str, n: u64) {
    let path = LOG.get().expect("durable test log is configured");
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .expect("open durable log");
    // 并发的订阅者各写一行：拼好后一次 append 写入，`writeln!` 分多次 write 会让两行交错。
    let line = format!("{kind} {n} {}\n", std::process::id());
    file.write_all(line.as_bytes()).expect("write durable log");
}

/// `(kind, n, pid)` 每行一条；多个进程以 append 方式写同一个文件。
pub(super) fn lines(path: &FsPath) -> Vec<(String, u64, u32)> {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    text.lines()
        .filter_map(|line| {
            let mut parts = line.split(' ');
            let kind = parts.next()?.to_owned();
            let n = parts.next()?.parse().ok()?;
            let pid = parts.next()?.parse().ok()?;
            Some((kind, n, pid))
        })
        .collect()
}

pub(super) fn count(path: &FsPath, kind: &str, n: u64) -> usize {
    lines(path)
        .iter()
        .filter(|(seen, value, _)| seen == kind && *value == n)
        .count()
}

pub(super) async fn wait_for(path: &FsPath, what: &str, done: impl Fn(&FsPath) -> bool) {
    tokio::time::timeout(EVENT_LIMIT, async {
        while !done(path) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what}; log: {:?}", lines(path)));
}

pub(super) fn sqlite_url(db: &FsPath) -> String {
    format!("sqlite://{}?mode=rwc", db.display())
}

/// Task 存储：缺省是临时 SQLite 文件；真实库轮次给出 URL，namespace 隔开共用同一个库的用例。
#[derive(Clone, Debug)]
pub(super) struct Storage {
    pub(super) url: String,
    pub(super) namespace: Option<String>,
}

impl Storage {
    pub(super) fn sqlite(db: &FsPath) -> Self {
        Self {
            url: sqlite_url(db),
            namespace: None,
        }
    }
}

pub(super) fn config(db: &FsPath, addr_file: Option<&FsPath>) -> ConfigLoader {
    config_at(&Storage::sqlite(db), addr_file)
}

pub(super) fn config_at(storage: &Storage, addr_file: Option<&FsPath>) -> ConfigLoader {
    let mut loader = ConfigLoader::testing();
    let url = storage.url.as_str();
    let cluster = crate::support::cluster_id();
    for (path, value) in [
        ("fabric.cluster.id", cluster.as_str()),
        ("server.http.bind", "127.0.0.1:0"),
        ("server.tcp.bind", "127.0.0.1:0"),
        ("server.udp.bind", "127.0.0.1:0"),
        ("fabric.cluster.bind", "127.0.0.1:0"),
        ("fabric.gossip.bind", "127.0.0.1:0"),
        ("tasks.storage.url", url),
        ("tasks.storage.lease_duration", "3s"),
    ] {
        loader = loader.with_override(path, value).expect("override");
    }
    if let Some(namespace) = &storage.namespace {
        loader = loader
            .with_override("tasks.storage.namespace", namespace.as_str())
            .expect("namespace override");
    }
    if let Some(addr_file) = addr_file {
        let addr_file = addr_file.display().to_string();
        loader = loader
            .with_override("server.addr_file", addr_file)
            .expect("addr_file override");
    }
    loader
}

pub(super) fn app(db: &FsPath, addr_file: Option<&FsPath>) -> App {
    app_with(config(db, addr_file))
}

/// `POST /emit/{from}/{count}` 依次 durable 地发出 `from..from + count`。
pub(super) fn app_with(loader: ConfigLoader) -> App {
    App::new().config(loader).routes(|router| {
        router.post("/emit/{from}/{count}", emit);
    })
}

async fn emit(
    ctx: AppCtx,
    Path((from, count)): Path<(u64, u64)>,
) -> std::result::Result<&'static str, AppErr> {
    for n in from..from + count {
        ctx.emit(Audited { n }).await?;
    }
    Ok("emitted")
}

pub(super) fn use_log(path: PathBuf) {
    LOG.set(path)
        .expect("durable log is configured once per process");
}

pub(super) fn fail_mailer(times: u64) {
    MAILER_FAILURES.store(times, Ordering::SeqCst);
}

pub(super) fn park_ledger() {
    PARK_LEDGER.store(true, Ordering::Relaxed);
}
