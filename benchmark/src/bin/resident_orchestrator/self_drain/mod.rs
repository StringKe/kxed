//! R14：进程自主摘流的滚动发布。负载端只按每秒一次的 `/readyz` 探测选目标，不像 R12 那样先摘池再发信号；
//! 三个进程逐个 SIGTERM、等退出、在同一槽位拉起新进程（`KXED_BENCH_SELF_DRAIN_NEXT_BIN` 可换成另一份 binary）。
//! 期间持续跑短请求、2s 慢请求与 WebSocket echo，结束时打印 HTTP 非 2xx 比例、WS 丢消息数与各进程退出前的停机计数。

mod pool;
mod ws;

use crate::process::{self, Settings, TempWorkspace, signal, wait_clean_exit, wait_exit};
use crate::{http, identify, launch, wait_converged};
use kxed_bench::launch::Launcher;
use pool::{Member, Pool};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use ws::WsCounts;

const NODES: usize = 3;
const FAST_CALLERS: usize = 8;
const SLOW_CALLERS: usize = 4;
const WS_CLIENTS: usize = 6;
const WARM_UP: Duration = Duration::from_secs(5);
const SETTLE: Duration = Duration::from_secs(5);
/// 部署模板给的退出窗口是 30s，超过就算框架没有在部署窗口内收尾。
const EXIT: Duration = Duration::from_secs(30);
const SAMPLE: Duration = Duration::from_millis(100);
const COUNTERS: [&str; 3] = [
    "kxed_shutdown_reject_total",
    "kxed_shutdown_cancel_total",
    "kxed_shutdown_redirect_total",
];

pub(super) async fn run(launcher: &Launcher, temp: &TempWorkspace) -> Result<(), String> {
    let bin = process::node_bin()?;
    let next_bin = std::env::var_os("KXED_BENCH_SELF_DRAIN_NEXT_BIN")
        .map_or_else(|| bin.clone(), PathBuf::from);
    let cluster_id = format!(
        "kxed-self-drain-{}-{}",
        std::process::id(),
        kxed_bench::epoch_ms()
    );
    let settings = Settings {
        launcher,
        bin: &bin,
        store: temp.path(),
        cluster_id: &cluster_id,
        quorum: NODES / 2 + 1,
        upstream: None,
        explicit_identity: false,
    };
    let next = Settings {
        launcher,
        bin: &next_bin,
        store: temp.path(),
        cluster_id: &cluster_id,
        quorum: NODES / 2 + 1,
        upstream: None,
        explicit_identity: false,
    };
    let mut nodes = launch(&settings, NODES).await?;
    let pool = Pool::new(
        nodes
            .iter()
            .map(|node| Member {
                http: node.http,
                ops: node.ops,
            })
            .collect(),
    );
    let ws_counts = Arc::new(WsCounts::default());
    let mut workers = vec![pool.spawn_prober()];
    workers.extend(pool.spawn_http(FAST_CALLERS, SLOW_CALLERS));
    workers.extend(ws::spawn(&pool, &ws_counts, WS_CLIENTS));
    tokio::time::sleep(WARM_UP).await;
    let converge = Duration::from_secs(30) + launcher.startup_allowance();

    for slot in 0..NODES {
        let retired = nodes[slot].pid().ok_or("R14: a running node has no pid")?;
        let watch = Watch::spawn(nodes[slot].ops);
        signal(retired, "-TERM").await?;
        let terminated = Instant::now();
        wait_exit(&mut nodes[slot], EXIT).await?;
        let exit_ms = terminated.elapsed().as_millis();
        let watched = watch.finish().await;
        process::respawn(&next, &mut nodes, slot)?;
        wait_converged(&nodes, NODES, converge).await?;
        identify(&mut nodes[slot..=slot]).await?;
        pool.replace(
            slot,
            Member {
                http: nodes[slot].http,
                ops: nodes[slot].ops,
            },
        );
        settle_into_pool(&pool, nodes[slot].http).await?;
        tokio::time::sleep(SETTLE).await;
        println!(
            "R14 roll={slot} retired_pid={retired} exit=0 exit_ms={exit_ms} unready_ms={} {} joined_pid={}",
            watched
                .unready_ms
                .map_or("never".into(), |ms| ms.to_string()),
            watched.counters_line(),
            nodes[slot].pid().unwrap_or_default(),
        );
    }

    pool.stop.store(true, Ordering::Release);
    for worker in workers {
        worker
            .await
            .map_err(|error| format!("R14: a load task panicked: {error}"))?;
    }
    for node in &nodes {
        signal(node.pid().ok_or("R14: a running node has no pid")?, "-TERM").await?;
    }
    wait_clean_exit(&mut nodes, EXIT).await?;
    println!(
        "R14 rolls={NODES} {} {}",
        pool.http_line(),
        ws_counts.line()
    );
    pool.verdict()?;
    ws_counts.verdict()
}

/// 替补进程必须先通过 `/readyz` 探测进入可用池再推进后续退役，避免集群可用副本跌至单节点。
async fn settle_into_pool(pool: &Pool, addr: SocketAddr) -> Result<(), String> {
    let started = Instant::now();
    while !pool.contains(addr) {
        if started.elapsed() >= EXIT {
            return Err(format!("R14: replacement {addr} never became ready"));
        }
        tokio::time::sleep(SAMPLE).await;
    }
    Ok(())
}

#[derive(Default)]
struct Watched {
    unready_ms: Option<u128>,
    counters: BTreeMap<&'static str, f64>,
}

impl Watched {
    fn counters_line(&self) -> String {
        COUNTERS
            .iter()
            .map(|name| match self.counters.get(name) {
                Some(value) => format!("{name}={value}"),
                None => format!("{name}=absent"),
            })
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// 退役进程的管理端口在停机期间仍然应答：记录 `/readyz` 首次非 200 的时刻，并保留最后一次读到的停机计数。
struct Watch {
    stop: Arc<std::sync::atomic::AtomicBool>,
    task: tokio::task::JoinHandle<Watched>,
}

impl Watch {
    fn spawn(ops: SocketAddr) -> Self {
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = stop.clone();
        let task = tokio::spawn(async move {
            let started = Instant::now();
            let mut watched = Watched::default();
            while !flag.load(Ordering::Acquire) {
                if watched.unready_ms.is_none() && http::ready_status(ops).await != Some(200) {
                    watched.unready_ms = Some(started.elapsed().as_millis());
                }
                if let Some(text) = http::metrics(ops).await {
                    for name in COUNTERS {
                        if let Some(value) = sum(&text, name) {
                            watched.counters.insert(name, value);
                        }
                    }
                }
                tokio::time::sleep(SAMPLE).await;
            }
            watched
        });
        Self { stop, task }
    }

    async fn finish(self) -> Watched {
        self.stop.store(true, Ordering::Release);
        self.task.await.unwrap_or_default()
    }
}

/// 同名 series 按全部 label 求和；指标文本中未出现该 series 时返回 `None`（格式化为 `absent`）。
fn sum(text: &str, name: &str) -> Option<f64> {
    let mut total = None;
    for line in text.lines().filter(|line| !line.starts_with('#')) {
        let Some((series, value)) = line.rsplit_once(' ') else {
            continue;
        };
        let bare = series.split_once('{').map_or(series, |(bare, _)| bare);
        if bare == name {
            if let Ok(value) = value.parse::<f64>() {
                *total.get_or_insert(0.0) += value;
            }
        }
    }
    total
}
