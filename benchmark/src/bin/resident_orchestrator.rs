//! Resident 多进程门禁：三个真实 `kxed-resident-node` 进程，验证同一实体在稳态、
//! owner 冻结（SIGSTOP/SIGCONT）与 owner crash（SIGKILL）下始终只有一个执行者，
//! 且计数在全部成功调用上严格连续：双 owner 或陈旧实例复用都会表现为计数回退或重复。

#[path = "resident_orchestrator/http.rs"]
mod http;
#[path = "resident_orchestrator/process.rs"]
mod process;

use http::{CounterReply, Outcome};
use process::{signal, spawn, takeover_window, wait_clean_exit, Node, Ports, Settings};
use std::time::{Duration, Instant};

const ROOM: &str = "room-1";
const NODES: usize = 3;

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let temp = match process::TempWorkspace::new() {
        Ok(temp) => temp,
        Err(error) => {
            eprintln!("FAIL {error}");
            std::process::exit(1);
        }
    };
    match run(&temp).await {
        Ok(()) => println!("RESIDENT PASS"),
        Err(error) => {
            // 失败时保留工作目录：node-*.log 是唯一的进程侧证据。
            eprintln!("FAIL {error}");
            eprintln!("logs kept at {}", temp.path().display());
            std::mem::forget(temp);
            std::process::exit(1);
        }
    }
}

/// 全局计数账本：每次成功调用恰好加一。`unknown` 记录结果未知（504/502）的
/// 调用数，允许后续值最多跳过这么多；除此之外任何回退、重复或跳号都是失败。
struct Ledger {
    last: u64,
    unknown: u64,
}

impl Ledger {
    fn record(&mut self, phase: &str, reply: CounterReply) -> Result<(), String> {
        let lowest = self.last + 1;
        let highest = self.last + 1 + self.unknown;
        if reply.value < lowest || reply.value > highest {
            return Err(format!(
                "{phase}: pid {} returned value {} but the ledger allows {lowest}..={highest}",
                reply.pid, reply.value
            ));
        }
        self.unknown = 0;
        self.last = reply.value;
        Ok(())
    }

    fn unknown(&mut self) {
        self.unknown += 1;
    }
}

/// 在 `deadline` 内反复调用直到成功；503 是可重试拒绝，504/502 记为结果未知。
async fn call_until_ok(
    node: &Node,
    ledger: &mut Ledger,
    phase: &str,
    deadline: Instant,
) -> Result<CounterReply, String> {
    loop {
        match http::increment(node.http, ROOM).await {
            Outcome::Reply(reply) => {
                ledger.record(phase, reply)?;
                return Ok(reply);
            }
            Outcome::Status(503) | Outcome::Unreachable => {}
            Outcome::Status(504) | Outcome::Status(502) => ledger.unknown(),
            Outcome::Status(other) => {
                return Err(format!(
                    "{phase}: node {} answered HTTP {other}",
                    node.index
                ))
            }
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "{phase}: node {} did not get a reply before the deadline",
                node.index
            ));
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

async fn wait_metric(
    node: &Node,
    series: &str,
    at_least: f64,
    timeout: Duration,
) -> Result<f64, String> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(text) = http::metrics(node.http).await {
            if let Some(value) = http::metric(&text, series) {
                if value >= at_least {
                    return Ok(value);
                }
            }
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "node {} never reported {series} >= {at_least}",
                node.index
            ));
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn wait_converged(nodes: &[Node], live: usize, timeout: Duration) -> Result<(), String> {
    let deadline = Instant::now() + timeout;
    for node in nodes {
        loop {
            if http::ready(node.http).await {
                if let Some(text) = http::metrics(node.http).await {
                    let live_ok =
                        http::metric(&text, "kxed_fabric_live_nodes") == Some(live as f64);
                    let placement_ok = http::metric(&text, "kxed_placement_degraded") == Some(0.0);
                    if live_ok && placement_ok {
                        break;
                    }
                }
            }
            if Instant::now() >= deadline {
                return Err(format!(
                    "node {} did not converge to {live} live nodes with a non-degraded placement view",
                    node.index
                ));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
    Ok(())
}

async fn run(temp: &process::TempWorkspace) -> Result<(), String> {
    let bin = process::node_bin()?;
    let cluster_id = format!(
        "kxed-resident-{}-{}",
        std::process::id(),
        kxed_bench::epoch_ms()
    );
    let settings = Settings {
        bin: &bin,
        store: temp.path(),
        cluster_id: &cluster_id,
        quorum: NODES / 2 + 1,
    };
    let ports: Vec<Ports> = (0..NODES)
        .map(|_| Ports::reserve())
        .collect::<Result<_, _>>()?;
    let gossip: Vec<String> = ports.iter().map(|port| port.gossip.to_string()).collect();
    let started = Instant::now();
    let mut nodes = Vec::with_capacity(NODES);
    for (index, port) in ports.iter().enumerate() {
        let seeds: Vec<&str> = gossip
            .iter()
            .enumerate()
            .filter(|(other, _)| *other != index)
            .map(|(_, seed)| seed.as_str())
            .collect();
        nodes.push(spawn(&settings, index, port, &seeds.join(","))?);
    }
    wait_converged(&nodes, NODES, Duration::from_secs(15)).await?;
    println!("R0 converge={}ms", started.elapsed().as_millis());

    let mut ledger = Ledger {
        last: 0,
        unknown: 0,
    };
    let owner = steady_state(&nodes, &mut ledger).await?;
    let survivor = freeze_and_resume(&mut nodes, &mut ledger, owner).await?;
    crash(&mut nodes, &mut ledger, survivor).await?;

    for node in &nodes {
        if let Some(pid) = node.pid() {
            signal(pid, "-TERM").await?;
        }
    }
    wait_clean_exit(&mut nodes, Duration::from_secs(20)).await?;
    println!("R5 clean_exit=true calls={}", ledger.last);
    Ok(())
}

/// R1：每个进程各发多轮调用，全部由同一个 pid 执行，计数严格连续。
async fn steady_state(nodes: &[Node], ledger: &mut Ledger) -> Result<u32, String> {
    let mut owner = None;
    for _round in 0..5 {
        for node in nodes {
            let deadline = Instant::now() + takeover_window() * 4;
            let reply = call_until_ok(node, ledger, "R1", deadline).await?;
            match owner {
                None => owner = Some(reply.pid),
                Some(pid) if pid != reply.pid => {
                    return Err(format!(
                        "R1: two executors observed: {pid} and {}",
                        reply.pid
                    ))
                }
                Some(_) => {}
            }
        }
    }
    let owner = owner.ok_or("R1: no owner observed")?;
    println!("R1 owner={owner} calls={}", ledger.last);
    Ok(owner)
}

fn node_by_pid(nodes: &[Node], pid: u32) -> Result<usize, String> {
    nodes
        .iter()
        .position(|node| node.pid() == Some(pid))
        .ok_or_else(|| format!("pid {pid} is not one of the nodes"))
}

/// R2/R3：冻结 owner 后其余进程在接管窗口内接管且计数延续；恢复后旧 owner
/// 必须先回收残留实例，之后无论归属落在谁手里，计数都不能回退。
async fn freeze_and_resume(
    nodes: &mut [Node],
    ledger: &mut Ledger,
    owner: u32,
) -> Result<u32, String> {
    let frozen = node_by_pid(nodes, owner)?;
    signal(owner, "-STOP").await?;
    let frozen_at = Instant::now();
    let others: Vec<usize> = (0..nodes.len()).filter(|index| *index != frozen).collect();
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut new_owner = None;
    for turn in 0.. {
        let node = &nodes[others[turn % others.len()]];
        let reply = call_until_ok(node, ledger, "R2", deadline).await?;
        if reply.pid == owner {
            return Err("R2: the frozen owner answered a call".into());
        }
        match new_owner {
            None => {
                new_owner = Some(reply.pid);
                println!(
                    "R2 takeover={}ms new_owner={}",
                    frozen_at.elapsed().as_millis(),
                    reply.pid
                );
            }
            Some(pid) if pid != reply.pid => {
                return Err(format!(
                    "R2: two executors after freeze: {pid} and {}",
                    reply.pid
                ))
            }
            Some(_) => {}
        }
        if turn >= 5 {
            break;
        }
    }

    signal(owner, "-CONT").await?;
    let resumed = &nodes[frozen];
    wait_metric(
        resumed,
        "kxed_placement_lease_teardown_total",
        1.0,
        Duration::from_secs(15),
    )
    .await?;
    wait_metric(
        resumed,
        r#"kxed_resident_deactivate_total{reason="relocated"}"#,
        1.0,
        Duration::from_secs(15),
    )
    .await?;
    let settle = Instant::now() + Duration::from_secs(3);
    let mut executors = std::collections::BTreeSet::new();
    while Instant::now() < settle {
        for node in nodes.iter() {
            let deadline = Instant::now() + Duration::from_secs(15);
            let reply = call_until_ok(node, ledger, "R3", deadline).await?;
            executors.insert(reply.pid);
        }
    }
    let final_owner = call_until_ok(
        &nodes[0],
        ledger,
        "R3",
        Instant::now() + Duration::from_secs(15),
    )
    .await?
    .pid;
    println!(
        "R3 resumed_pid={owner} executors_seen={:?} final_owner={final_owner} calls={}",
        executors, ledger.last
    );
    Ok(final_owner)
}

/// R4：SIGKILL 当前 owner，其余进程接管且计数延续。
async fn crash(nodes: &mut [Node], ledger: &mut Ledger, owner: u32) -> Result<(), String> {
    let killed = node_by_pid(nodes, owner)?;
    signal(owner, "-KILL").await?;
    nodes[killed].forget();
    let killed_at = Instant::now();
    let others: Vec<usize> = (0..nodes.len()).filter(|index| *index != killed).collect();
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut new_owner = None;
    for turn in 0..6 {
        let node = &nodes[others[turn % others.len()]];
        let reply = call_until_ok(node, ledger, "R4", deadline).await?;
        match new_owner {
            None => {
                new_owner = Some(reply.pid);
                println!(
                    "R4 takeover={}ms new_owner={}",
                    killed_at.elapsed().as_millis(),
                    reply.pid
                );
            }
            Some(pid) if pid != reply.pid => {
                return Err(format!(
                    "R4: two executors after crash: {pid} and {}",
                    reply.pid
                ))
            }
            Some(_) => {}
        }
    }
    Ok(())
}
