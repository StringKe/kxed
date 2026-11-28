mod over_limit;
mod process;
mod wait;

use kxed_bench::launch::Launcher;
use kxed_bench::{epoch_ms, BenchCommand};
use process::{
    node_bin, signal, spawn_node, wait_clean_exit, write_command, NodeProcess, NodeSpec,
};
use std::time::{Duration, Instant};
use wait::{
    identify, issue_and_wait, received_delta, received_snapshot, wait_announce, wait_cluster,
    wait_command_results, wait_sessions, wait_user_received, wait_user_routes,
};

const O2_BUSY_LIMIT_US: u64 = 10_000;
/// seed 通告只是就绪守护，不是 PASS 条件；首次 exec 叠加磁盘压力实测接近 1s，上限留足余量防挂死即可。
const SEED_ANNOUNCE_LIMIT: Duration = Duration::from_secs(5);

#[tokio::main(flavor = "current_thread")]
async fn main() {
    kxed_bench::require_release_build();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let outcome = match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        [] => run().await.map(|()| println!("ORCH PASS")),
        ["over-limit"] => over_limit::run().await,
        _ => Err("usage: kxed-fabric-orchestrator [over-limit]".into()),
    };
    if let Err(error) = outcome {
        eprintln!("FAIL {error}");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), String> {
    let count = match std::env::var("KXED_BENCH_FABRIC_N") {
        Err(std::env::VarError::NotPresent) => 10,
        Ok(value) => value.parse::<usize>().map_err(|error| {
            format!("KXED_BENCH_FABRIC_N={value:?} is not a process count: {error}")
        })?,
        Err(error) => return Err(format!("KXED_BENCH_FABRIC_N: {error}")),
    };
    if !(10..=31).contains(&count) {
        return Err(
            "KXED_BENCH_FABRIC_N must be in 10..=31 so the late node remains within 32".into(),
        );
    }
    let node_bin = node_bin()?;
    let launcher = Launcher::from_env_measuring(count)?;
    let allowance = launcher.startup_allowance();
    let startup_limit = Duration::from_millis(2000) + allowance;
    let startup_limit_ms = startup_limit.as_millis();
    println!(
        "ORCH_CONFIG {}",
        kxed::serde_json::json!({
            "nodes": count, "late_nodes": 2, "late_slots": 1, "launcher": launcher.kind(),
            "launcher_settings": launcher.settings(), "instances": launcher.instances(count + 1)?,
            "startup_allowance_ms": allowance.as_millis() as u64,
            "startup_allowance_scope": "announce wait, O1, O1c, O4b rejoin and O6 limits; O2-O5 and O4b detection unchanged",
        })
    );
    let temp = process::TempWorkspace::new(&launcher.work_root()?)?;
    let cluster_id = format!("kxed-bench-{}-{}", std::process::id(), epoch_ms());

    // 首节点没有 seeds，quorum 只能是 1；其余节点按目标规模的多数派配置。
    let quorum = count / 2 + 1;
    let mut nodes = Vec::<NodeProcess>::new();
    let first = NodeSpec {
        bin: &node_bin,
        temp: temp.path(),
        seed: "",
        cluster_id: &cluster_id,
        quorum: 1,
    };
    let seed_started = Instant::now();
    nodes.push(spawn_node(&launcher, 0, 0, &first)?);
    let first_announce = wait_announce(&mut nodes[0], SEED_ANNOUNCE_LIMIT + allowance).await?;
    println!("O1_SEED_BOOT {}ms", seed_started.elapsed().as_millis());
    // O1 从 seed 可达时起算：macOS 首次 exec 新写出的二进制要先过系统评估，这段不是汇合耗时。
    let join_started = Instant::now();
    let seed = first_announce.gossip.to_string();
    let member = NodeSpec {
        seed: &seed,
        quorum,
        ..first
    };
    for index in 1..count {
        nodes.push(spawn_node(&launcher, index, index, &member)?);
    }
    wait_cluster(&mut nodes, count, startup_limit).await?;
    let o1_ms = join_started.elapsed().as_millis();
    println!("O1 {o1_ms}ms");
    println!("O1b sessions={}", count - 1);
    if o1_ms > startup_limit_ms {
        return Err(format!("O1 {o1_ms}ms > {startup_limit_ms}ms"));
    }
    identify(&mut nodes)?;

    let before_o2 = received_snapshot(&nodes)?;
    let o2 = issue_and_wait(&mut nodes, 1, "tell", 500).await?;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let o2_received = received_delta(&nodes, &before_o2)?;
    let o2_ok: u64 = o2.iter().map(|result| result.ok).sum();
    let o2_busy: u64 = o2.iter().map(|result| result.busy).sum();
    let o2_errors: u64 = o2.iter().map(|result| result.errors).sum();
    let o2_busy_us = o2
        .iter()
        .map(|result| result.max_busy_us)
        .max()
        .unwrap_or(0);
    println!(
        "O2 ok={} busy={} errors={} received_delta={} max_busy={}us",
        o2_ok, o2_busy, o2_errors, o2_received, o2_busy_us
    );
    if o2_ok == 0 || o2_received == 0 || o2_errors != 0 || o2_busy_us > O2_BUSY_LIMIT_US {
        return Err("O2 did not perform a healthy real mesh tell run".into());
    }

    // O3 只用一个健康 source 向一个 peer 发起有界请求，避免把多源竞争计入延迟。
    let o3 = issue_and_wait(&mut nodes[..1], 2, "ask", 500).await?;
    let o3_ok: u64 = o3.iter().map(|result| result.ok).sum();
    let o3_busy: u64 = o3.iter().map(|result| result.busy).sum();
    let o3_errors: u64 = o3.iter().map(|result| result.errors).sum();
    let o3_p50 = o3.iter().map(|result| result.p50_us).max().unwrap_or(0);
    let o3_p99 = o3.iter().map(|result| result.p99_us).max().unwrap_or(0);
    println!(
        "O3 ok={} busy={} errors={} p50={}us p99={}us",
        o3_ok, o3_busy, o3_errors, o3_p50, o3_p99
    );
    if o3_ok == 0 || o3_busy != 0 || o3_errors != 0 || o3_p99 == 0 || o3_p99 >= 1000 {
        return Err(format!(
            "O3 requires healthy localhost p99 < 1000us, got {o3_p99}us"
        ));
    }

    let late_started = Instant::now();
    nodes.push(spawn_node(&launcher, count, count, &member)?);
    wait_cluster(&mut nodes, count + 1, startup_limit).await?;
    let o1c_ms = late_started.elapsed().as_millis();
    println!("O1c {o1c_ms}ms");
    if o1c_ms > startup_limit_ms {
        return Err(format!("O1c {o1c_ms}ms > {startup_limit_ms}ms"));
    }
    identify(&mut nodes)?;

    let holder_index = count;
    let bind = issue_and_wait(&mut nodes[holder_index..], 3, "bind-user", 0).await?;
    let bind = bind
        .first()
        .ok_or_else(|| "O4u bind-user returned no result".to_string())?;
    if bind.ok != 1 || bind.busy != 0 || bind.no_route != 0 || bind.errors != 0 {
        return Err(format!("O4u holder did not bind user: {bind:?}"));
    }
    let _source_route = wait_user_routes(&mut nodes[0], 1, Duration::from_millis(2000)).await?;
    let holder_status =
        wait_user_routes(&mut nodes[holder_index], 1, Duration::from_millis(2000)).await?;
    let delivered = issue_and_wait(&mut nodes[..1], 3, "tell-user", 0).await?;
    let delivered = delivered
        .first()
        .ok_or_else(|| "O4u tell-user returned no result".to_string())?;
    if delivered.ok != 1 || delivered.busy != 0 || delivered.no_route != 0 || delivered.errors != 0
    {
        return Err(format!("O4u pre-kill user delivery failed: {delivered:?}"));
    }
    let holder_delta = wait_user_received(
        &mut nodes[holder_index],
        holder_status.user_received,
        Duration::from_millis(2000),
    )
    .await?;

    let kill_started = Instant::now();
    let late_status = nodes.last_mut().expect("late node").kill().await?;
    if late_status.success() {
        return Err("O4 victim exited successfully instead of being killed".into());
    }
    let _dead = nodes.pop().expect("late node");
    let session_started = Instant::now();
    wait_sessions(&mut nodes, count - 1, Duration::from_secs(2)).await?;
    println!("O4s {}ms", session_started.elapsed().as_millis());
    wait_cluster(&mut nodes, count, Duration::from_millis(6000)).await?;
    let o4_ms = kill_started.elapsed().as_millis();
    println!("O4 {o4_ms}ms");
    if o4_ms > 6000 {
        return Err(format!("O4 {o4_ms}ms > 6000ms"));
    }

    let route_after = wait_user_routes(&mut nodes[0], 0, Duration::from_millis(500)).await?;
    let no_route = issue_and_wait(&mut nodes[..1], 4, "tell-user", 0).await?;
    let no_route = no_route
        .first()
        .ok_or_else(|| "O4u post-kill tell-user returned no result".to_string())?;
    if no_route.ok != 0 || no_route.busy != 0 || no_route.no_route != 1 || no_route.errors != 0 {
        return Err(format!(
            "O4u post-kill tell-user was not exactly NoRoute: {no_route:?}"
        ));
    }
    println!(
        "O4u before_ok={} holder_delta={} after_no_route={} routes_after={}",
        delivered.ok, holder_delta, no_route.no_route, route_after.user_routes
    );

    let before_o5 = received_snapshot(&nodes)?;
    let o5 = issue_and_wait(&mut nodes, 5, "tell", 300).await?;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let o5_received = received_delta(&nodes, &before_o5)?;
    let o5_ok: u64 = o5.iter().map(|result| result.ok).sum();
    let o5_errors: u64 = o5.iter().map(|result| result.errors).sum();
    println!(
        "O5 ok={} errors={} received_delta={}",
        o5_ok, o5_errors, o5_received
    );
    if o5_ok == 0 || o5_received == 0 || o5_errors != 0 {
        return Err("O5 remaining mesh did not deliver new tells".into());
    }

    // O4 的 late 进程已被回收，O4b 的新进程复用它的实例位，多机放置只需要 N+1 台机器。
    nodes.push(spawn_node(&launcher, count, count + 1, &member)?);
    wait_cluster(&mut nodes, count + 1, startup_limit).await?;
    identify(&mut nodes)?;
    let stopped_pid = nodes
        .last()
        .and_then(NodeProcess::id)
        .ok_or_else(|| "O4b node has no pid".to_string())?;
    // 负载在 SIGSTOP 之后才开始，ok 计数只来自停止进程尚未被 phi 摘除的窗口。
    signal(stopped_pid, "-STOP").await?;
    let stop_started = Instant::now();
    let o4b_command = BenchCommand {
        seq: 6,
        op: "tell".into(),
        start_ms: epoch_ms() + 50,
        duration_ms: 6000,
    };
    for node in &nodes[..count] {
        write_command(node, &o4b_command)?;
    }
    wait_cluster(&mut nodes[..count], count, Duration::from_millis(10_000)).await?;
    let o4b_ms = stop_started.elapsed().as_millis();
    println!("O4b {o4b_ms}ms");
    if o4b_ms > 10_000 {
        return Err(format!("O4b {o4b_ms}ms > 10000ms"));
    }
    let o4b_load = wait_command_results(
        &mut nodes[..count],
        o4b_command.seq,
        "tell",
        Duration::from_secs(7),
    )
    .await?;
    if o4b_load.iter().map(|result| result.ok).sum::<u64>() == 0 {
        return Err("O4b had no application load while phi removed the stopped node".into());
    }
    // SIGKILL 直接结束停止态进程；先 SIGCONT 会让它在两次远程信号之间恢复 gossip 重新入列，随后不发 Departing 就消失，O6 的最终快照只能等到 deadline。
    let stopped_status = nodes.last_mut().expect("stopped node").kill().await?;
    if stopped_status.success() {
        return Err("O4b victim exited successfully instead of being killed".into());
    }
    let _stopped = nodes.pop().expect("stopped node");

    for node in &nodes {
        write_command(
            node,
            &BenchCommand {
                seq: 7,
                op: "stop".into(),
                start_ms: epoch_ms(),
                duration_ms: 0,
            },
        )?;
    }
    let shutdown_started = Instant::now();
    wait_clean_exit(&mut nodes, startup_limit).await?;
    let o6_ms = shutdown_started.elapsed().as_millis();
    println!("O6 {o6_ms}ms");
    if o6_ms > startup_limit_ms {
        return Err(format!("O6 {o6_ms}ms > {startup_limit_ms}ms"));
    }
    Ok(())
}
