//! 活进程数超过 `MAX_NODES` 时的 fail-closed 证明：先起满 32 个完整应用进程，再加第 33 个，逐项核对 session、指标、Resident 放置、HTTP 与 readiness，最后让第 33 个退出确认放置恢复。
//! 只证明功能性 fail-closed，不测性能；N>32 的容量不在支持范围内（`docs/how-to/SCALING.md`）。

mod node;
mod probe;

use crate::process::{node_bin, signal, TempWorkspace};
use kxed_bench::epoch_ms;
use kxed_bench::launch::Launcher;
use kxed_runtime::fabric::MAX_NODES;
use node::{wait_clean_exit, Node, Spec};
use probe::{gauges, status, Gauges};
use std::time::{Duration, Instant};

const STARTUP_LIMIT: Duration = Duration::from_secs(90);
const DETECT_LIMIT: Duration = Duration::from_secs(30);
const RECOVER_LIMIT: Duration = Duration::from_secs(45);
/// `/readyz` 对放置面 degraded 的容忍窗口是 30s（`crates/kxed/src/runtime/placement.rs`）；
/// 超限状态持续越过它之后再检查，才能证明 readiness 不因超限翻转。
const READINESS_HOLD: Duration = Duration::from_secs(40);
const SETTLE: Duration = Duration::from_secs(3);
const QUORUM: usize = MAX_NODES / 2 + 1;

pub(super) async fn run() -> Result<(), String> {
    let launcher = Launcher::from_env()?;
    if launcher.isolated() {
        return Err("over-limit starts 33 processes on one host; unset KXED_BENCH_LAUNCHER".into());
    }
    let bin = resident_node_bin()?;
    let temp = TempWorkspace::new(&launcher.work_root()?)?;
    std::fs::create_dir_all(temp.path().join("store")).map_err(|error| error.to_string())?;
    let cluster_id = format!("kxed-over-limit-{}-{}", std::process::id(), epoch_ms());
    let spec = Spec {
        launcher: &launcher,
        bin: &bin,
        dir: temp.path(),
        cluster_id: &cluster_id,
        quorum: QUORUM,
        generation: epoch_ms(),
    };
    let mut nodes = (0..=MAX_NODES)
        .map(|index| Node::reserve(&launcher, index))
        .collect::<Result<Vec<_>, _>>()?;
    // 0 号进程指向 1 号，其余指向 0 号：没有任何一个进程以自己为 seed。
    let seeds = [nodes[1].gossip().to_string(), nodes[0].gossip().to_string()];
    for index in 0..MAX_NODES {
        nodes[index].start(&spec, &seeds[usize::from(index != 0)])?;
    }

    let started = Instant::now();
    let base = wait_all(
        &mut nodes[..MAX_NODES],
        &spec,
        STARTUP_LIMIT,
        "full cluster",
        |g| {
            g.live_nodes == MAX_NODES as u64
                && g.sessions == MAX_NODES as u64 - 1
                && g.over_capacity == 0
        },
    )
    .await?;
    expect_all_ok(&nodes[..MAX_NODES], "/readyz", "GET", STARTUP_LIMIT).await?;
    println!(
        "OL0 nodes={MAX_NODES} sessions={} over_capacity=0 ready_after={}ms",
        base[0].sessions,
        started.elapsed().as_millis()
    );
    let owner = expect_status(&nodes[0], "POST", "/counter/ol-base", 200, RECOVER_LIMIT).await?;
    println!("OL1 baseline resident call status={owner}");

    nodes[MAX_NODES].start(&spec, &seeds[1])?;
    let over_since = Instant::now();
    let all = wait_all(&mut nodes, &spec, DETECT_LIMIT, "over capacity", |g| {
        g.over_capacity == 1 && g.live_nodes == MAX_NODES as u64 + 1
    })
    .await?;
    println!(
        "OL2 over_capacity=1 on {}/{} nodes live_nodes={} degraded_over_limit_on={} detect={}ms",
        all.len(),
        nodes.len(),
        all[0].live_nodes,
        all.iter().filter(|g| g.degraded_over_limit == 1).count(),
        over_since.elapsed().as_millis()
    );
    if let Some(index) = all.iter().position(|g| g.degraded_over_limit != 1) {
        return Err(format!(
            "node {index} did not report placement degraded reason over_limit: {:?}",
            all[index]
        ));
    }

    tokio::time::sleep(SETTLE).await;
    let settled = snapshot(&nodes).await?;
    let (members, late) = settled.split_at(MAX_NODES);
    let members_ok = members.iter().all(|g| g.sessions == MAX_NODES as u64 - 1);
    println!(
        "OL3 member_sessions={:?} late_sessions={} member_sessions_unchanged={members_ok}",
        members.iter().map(|g| g.sessions).max(),
        late[0].sessions
    );
    if !members_ok || late[0].sessions != 0 {
        return Err(format!(
            "over-limit node must have no session and leave members at {}: {settled:?}",
            MAX_NODES - 1
        ));
    }

    for node in &nodes {
        let path = format!("/counter/ol-new-{}", node.index);
        let code = status(node.http, "POST", &path).await;
        if code != Some(503) {
            return Err(format!(
                "node {} answered {code:?} for a new Resident key while over capacity, want 503",
                node.index
            ));
        }
    }
    println!(
        "OL4 new Resident keys status=503 on {}/{} nodes",
        nodes.len(),
        nodes.len()
    );

    expect_all_ok(&nodes, "/probe", "GET", DETECT_LIMIT).await?;
    expect_all_ok(&nodes[..MAX_NODES], "/readyz", "GET", DETECT_LIMIT).await?;
    let hold = READINESS_HOLD.saturating_sub(over_since.elapsed());
    tokio::time::sleep(hold).await;
    ensure_alive(&mut nodes, &spec)?;
    expect_all_ok(&nodes, "/probe", "GET", Duration::ZERO).await?;
    expect_all_ok(&nodes[..MAX_NODES], "/readyz", "GET", Duration::ZERO).await?;
    // 第 33 个进程从未与任何人收敛过放置视图：冷启动 degraded 不是抖动，不声明 ready，流量不会被导向它。
    expect_status(&nodes[MAX_NODES], "GET", "/readyz", 503, Duration::ZERO).await?;
    println!(
        "OL5 http=200 on {}/{} nodes, readyz=200 on {MAX_NODES} members and 503 on the joiner after {}s over capacity",
        nodes.len(),
        nodes.len(),
        over_since.elapsed().as_secs()
    );

    nodes[MAX_NODES].kill().await?;
    let recover = Instant::now();
    let after = wait_all(
        &mut nodes[..MAX_NODES],
        &spec,
        RECOVER_LIMIT,
        "recovery",
        |g| {
            g.over_capacity == 0
                && g.live_nodes == MAX_NODES as u64
                && g.sessions == MAX_NODES as u64 - 1
                && g.degraded_over_limit == 0
        },
    )
    .await?;
    for node in &nodes[..MAX_NODES] {
        let path = format!("/counter/ol-after-{}", node.index);
        expect_status(node, "POST", &path, 200, RECOVER_LIMIT).await?;
    }
    println!(
        "OL6 over_capacity=0 on {}/{} nodes, Resident calls 200 again after {}ms",
        after.len(),
        MAX_NODES,
        recover.elapsed().as_millis()
    );

    for node in &nodes[..MAX_NODES] {
        let pid = node.pid().ok_or("running node has no pid")?;
        signal(pid, "-TERM").await?;
    }
    wait_clean_exit(&mut nodes[..MAX_NODES], DETECT_LIMIT).await?;
    println!("OVER_LIMIT PASS");
    Ok(())
}

fn resident_node_bin() -> Result<std::path::PathBuf, String> {
    if let Some(path) = std::env::var_os("KXED_BENCH_RESIDENT_NODE_BIN") {
        return Ok(path.into());
    }
    let sibling = node_bin()?.with_file_name("kxed-resident-node");
    if sibling.is_file() {
        Ok(sibling)
    } else {
        Err(format!(
            "missing {}; build `cargo build --locked --release -p kxed-bench --bins`",
            sibling.display()
        ))
    }
}

fn ensure_alive(nodes: &mut [Node], spec: &Spec<'_>) -> Result<(), String> {
    for node in nodes.iter_mut().filter(|node| node.is_running()) {
        node.ensure_running(&spec.log(node.index))?;
    }
    Ok(())
}

async fn snapshot(nodes: &[Node]) -> Result<Vec<Gauges>, String> {
    let mut all = Vec::with_capacity(nodes.len());
    for node in nodes {
        all.push(
            gauges(node.ops)
                .await
                .ok_or_else(|| format!("node {} /metrics is unreachable", node.index))?,
        );
    }
    Ok(all)
}

/// 全部进程的 `/metrics` 同时满足 `done` 才返回；超时时错误里带最后一次的全部取值。
async fn wait_all(
    nodes: &mut [Node],
    spec: &Spec<'_>,
    limit: Duration,
    what: &str,
    done: impl Fn(&Gauges) -> bool,
) -> Result<Vec<Gauges>, String> {
    let started = Instant::now();
    let mut last = Vec::new();
    while started.elapsed() <= limit {
        ensure_alive(nodes, spec)?;
        match snapshot(nodes).await {
            Ok(all) if all.iter().all(&done) => return Ok(all),
            Ok(all) => last = all,
            Err(_) => {}
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    Err(format!(
        "{what} did not converge within {limit:?}: {last:?}"
    ))
}

async fn expect_status(
    node: &Node,
    method: &str,
    path: &str,
    want: u16,
    limit: Duration,
) -> Result<u16, String> {
    let addr = if path.starts_with("/readyz") || path.starts_with("/metrics") {
        node.ops
    } else {
        node.http
    };
    let started = Instant::now();
    loop {
        let last = status(addr, method, path).await;
        if last == Some(want) {
            return Ok(want);
        }
        if started.elapsed() >= limit {
            return Err(format!(
                "node {} {method} {path} answered {last:?}, want {want}",
                node.index
            ));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// `limit` 为零时只试一次，用来证明某个状态此刻就成立而不是稍后才成立。
async fn expect_all_ok(
    nodes: &[Node],
    path: &str,
    method: &str,
    limit: Duration,
) -> Result<(), String> {
    for node in nodes {
        expect_status(node, method, path, 200, limit).await?;
    }
    Ok(())
}
