#[path = "orchestrator/process.rs"]
mod process;
#[path = "orchestrator/wait.rs"]
mod wait;

use kxed_bench::{epoch_ms, BenchCommand};
use process::{node_bin, signal, spawn_node, wait_clean_exit, write_command, NodeProcess};
use std::time::{Duration, Instant};
use wait::{
    issue_and_wait, received_delta, received_snapshot, wait_announce, wait_cluster,
    wait_command_results, wait_sessions, wait_user_received, wait_user_routes,
};

const O2_BUSY_LIMIT_US: u64 = 10_000;

#[tokio::main(flavor = "current_thread")]
async fn main() {
    match run().await {
        Ok(()) => println!("ORCH PASS"),
        Err(error) => {
            eprintln!("FAIL {error}");
            std::process::exit(1);
        }
    }
}

async fn run() -> Result<(), String> {
    let count = std::env::var("KXED_N")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(10);
    if !(10..=31).contains(&count) {
        return Err("KXED_N must be in 10..=31 so the late node remains within 32".into());
    }
    let node_bin = node_bin()?;
    let temp = process::TempWorkspace::new()?;
    let cluster_id = format!("kxed-bench-{}-{}", std::process::id(), epoch_ms());
    let overall_started = Instant::now();

    // 首节点没有 seeds，quorum 只能是 1；其余节点按目标规模的多数派配置。
    let quorum = count / 2 + 1;
    let mut nodes = Vec::<NodeProcess>::new();
    nodes.push(spawn_node(&node_bin, temp.path(), 0, "", &cluster_id, 1)?);
    let first_announce = wait_announce(&mut nodes[0], Duration::from_secs(1)).await?;
    let seed = first_announce.gossip.to_string();
    for index in 1..count {
        nodes.push(spawn_node(
            &node_bin,
            temp.path(),
            index,
            &seed,
            &cluster_id,
            quorum,
        )?);
    }
    wait_cluster(&mut nodes, count, Duration::from_millis(2000)).await?;
    let o1_ms = overall_started.elapsed().as_millis();
    println!("O1 {o1_ms}ms");
    println!("O1b sessions={}", count - 1);
    if o1_ms > 2000 {
        return Err(format!("O1 {o1_ms}ms > 2000ms"));
    }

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

    // O3 是 latency gate，因此由一个健康 source 轮转整个 member snapshot。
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
    nodes.push(spawn_node(
        &node_bin,
        temp.path(),
        count,
        &seed,
        &cluster_id,
        quorum,
    )?);
    wait_cluster(&mut nodes, count + 1, Duration::from_millis(2000)).await?;
    let o1c_ms = late_started.elapsed().as_millis();
    println!("O1c {o1c_ms}ms");
    if o1c_ms > 2000 {
        return Err(format!("O1c {o1c_ms}ms > 2000ms"));
    }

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

    nodes.push(spawn_node(
        &node_bin,
        temp.path(),
        count + 1,
        &seed,
        &cluster_id,
        quorum,
    )?);
    wait_cluster(&mut nodes, count + 1, Duration::from_millis(2000)).await?;
    let stopped_pid = nodes
        .last()
        .and_then(NodeProcess::id)
        .ok_or_else(|| "O4b node has no pid".to_string())?;
    let o4b_command = BenchCommand {
        seq: 6,
        op: "tell".into(),
        start_ms: epoch_ms() + 100,
        duration_ms: 6000,
    };
    for node in &nodes[..count] {
        write_command(node, &o4b_command)?;
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    signal(stopped_pid, "-STOP").await?;
    let stop_started = Instant::now();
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
    signal(stopped_pid, "-CONT").await?;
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
    wait_clean_exit(&mut nodes, Duration::from_millis(2000)).await?;
    let o6_ms = shutdown_started.elapsed().as_millis();
    println!("O6 {o6_ms}ms");
    if o6_ms > 2000 {
        return Err(format!("O6 {o6_ms}ms > 2000ms"));
    }
    Ok(())
}
