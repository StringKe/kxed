//! C2 游戏房间：真实 full-backend 进程上的 `GameRoom` tick 封盘、`TaskAffinity` 结算与接管。
//! 判据只看房间快照与 `/metrics`：同一激活内每分恰好落账一次，换了激活只计新激活收下的分，
//! 旧激活的迟到回执不入账；每个回合只有一个结算 Task，亲和转发全部执行成功。

pub(crate) mod client;
pub(crate) mod ledger;
pub(crate) mod spawn;
pub(crate) mod window;

use crate::support::freeze::stop_outside_write_lock;
use crate::support::{self, jwt::Signer, process::stop_cleanly};
use anyhow::{bail, ensure, Result};
use client::Client;
use ledger::Tally;
use spawn::Cluster;
use std::process::Command;
use std::time::Duration;
use window::{
    active_rooms, rooms, score_all, settle, task_counters, wait_converged, wait_stable,
    wait_takeover_settled, Books,
};

pub fn run() -> Result<()> {
    if !cfg!(unix) {
        bail!("rooms-cluster requires POSIX signals");
    }
    let root = support::workspace_root();
    support::run(Command::new("cargo").current_dir(&root).args([
        "build",
        "--locked",
        "-p",
        "kxed-example-full-backend",
    ]))?;
    let binary = support::target_directory(&root)?
        .join("debug")
        .join("kxed-example-full-backend");
    for count in [1, 3] {
        let temporary = tempfile::Builder::new()
            .prefix("kxed-rooms-cluster-")
            .tempdir()?;
        let (signer, key) = Signer::random()?;
        let env = vec![
            ("KXED__AUTH__JWT__SECRET".to_owned(), key),
            (
                "KXED__SESSION__COOKIE__PROTECTION__KEY_BASE64".to_owned(),
                session_key()?,
            ),
        ];
        let client = Client::new(&signer.operator()?);
        let mut cluster = Cluster::start(&binary, temporary.path(), count, env)?;
        let result = if count == 1 {
            single(&client, &mut cluster)
        } else {
            three(&client, &mut cluster)
        }
        .and_then(|()| shutdown(&mut cluster));
        if let Err(error) = result {
            cluster.cleanup();
            for log in cluster.logs() {
                eprintln!(
                    "=== {} ===\n{}",
                    log.display(),
                    support::failure_log_tail(&log)
                );
            }
            return Err(error);
        }
    }
    println!("PASS: rooms-cluster");
    Ok(())
}

fn single(client: &Client, cluster: &mut Cluster) -> Result<()> {
    wait_converged(client, cluster, 1)?;
    ensure!(
        !wait_takeover_settled(client, cluster)?,
        "N=1 without seeds has no predecessor, yet the takeover gate was closed after /readyz"
    );
    let rooms = rooms("solo", 4);
    let mut books = Books::default();
    let window = score_all(client, cluster, &rooms, 7)?;
    let settled = settle(
        client,
        cluster,
        &mut books,
        &rooms,
        Tally::default(),
        window,
    )?;
    println!("C2 N=1 first window unknown={}", settled.unknown);
    let pid = cluster.nodes[0].pid().expect("node 0 runs");
    let carried = score_all(client, cluster, &rooms, 4)?;
    freeze(cluster, 0, Duration::from_secs(2))?;
    wait_converged(client, cluster, 1)?;
    let window = score_all(client, cluster, &rooms, 5)?;
    let settled = settle(client, cluster, &mut books, &rooms, carried, window)?;
    println!(
        "C2 N=1 freeze pid={pid} reactivated={}/{} unknown={}",
        settled.moved.len(),
        rooms.len(),
        settled.unknown
    );
    let carried = score_all(client, cluster, &rooms, 3)?;
    signal(pid, "-KILL")?;
    cluster.nodes[0].forget();
    cluster.relaunch(0)?;
    wait_converged(client, cluster, 1)?;
    let window = score_all(client, cluster, &rooms, 6)?;
    let settled = settle(client, cluster, &mut books, &rooms, carried, window)?;
    ensure!(
        settled.moved.len() == rooms.len(),
        "N=1 restart kept {} activations alive",
        rooms.len() - settled.moved.len()
    );
    println!(
        "C2 N=1 PASS restart reactivated={}/{} unknown={}",
        settled.moved.len(),
        rooms.len(),
        settled.unknown
    );
    Ok(())
}

fn three(client: &Client, cluster: &mut Cluster) -> Result<()> {
    wait_converged(client, cluster, 3)?;
    // 承载 Resident 的进程在接管门控第一次放行后才返回 200，全部进程 ready 时 gauge 已经是 1。
    ensure!(
        !wait_takeover_settled(client, cluster)?,
        "a node answered /readyz 200 while its takeover gate still held cold activations"
    );
    let rooms = rooms("arena", 12);
    let mut books = Books::default();
    map_owners(client, cluster, &rooms)?;
    let before = task_counters(client, cluster)?;
    let window = score_all(client, cluster, &rooms, 7)?;
    let settled = settle(
        client,
        cluster,
        &mut books,
        &rooms,
        Tally::default(),
        window,
    )?;
    check_affinity(&before, &task_counters(client, cluster)?, Some(rooms.len()))?;
    println!("C2 N=3 first window unknown={}", settled.unknown);

    let frozen = busiest(client, cluster)?;
    let carried = score_all(client, cluster, &rooms, 4)?;
    let pid = cluster.nodes[frozen].pid().expect("frozen node runs");
    stop_outside_write_lock(pid, &cluster.database())?;
    cluster.nodes[frozen].frozen = true;
    let window = score_all(client, cluster, &rooms, 5)?;
    let settled = settle(client, cluster, &mut books, &rooms, carried, window)?;
    ensure!(
        !settled.moved.is_empty(),
        "no room moved off the frozen node {frozen}"
    );
    println!(
        "C2 N=3 sigstop node={frozen} moved={}/{} unknown={}",
        settled.moved.len(),
        rooms.len(),
        settled.unknown
    );
    signal(pid, "-CONT")?;
    cluster.nodes[frozen].frozen = false;
    wait_converged(client, cluster, 3)?;
    wait_stable(client, cluster, &mut books, &rooms)?;
    let before = task_counters(client, cluster)?;
    let window = score_all(client, cluster, &rooms, 2)?;
    let settled = settle(
        client,
        cluster,
        &mut books,
        &rooms,
        Tally::default(),
        window,
    )?;
    check_affinity(&before, &task_counters(client, cluster)?, None)?;
    println!(
        "C2 N=3 sigcont rejoined, steady window settled on room owners unknown={}",
        settled.unknown
    );

    let victim = busiest(client, cluster)?;
    let carried = score_all(client, cluster, &rooms, 3)?;
    let pid = cluster.nodes[victim].pid().expect("victim runs");
    signal(pid, "-KILL")?;
    cluster.nodes[victim].forget();
    let window = score_all(client, cluster, &rooms, 6)?;
    let settled = settle(client, cluster, &mut books, &rooms, carried, window)?;
    ensure!(
        !settled.moved.is_empty(),
        "no room moved off the killed node {victim}"
    );
    println!(
        "C2 N=3 PASS sigkill node={victim} moved={}/{} unknown={}",
        settled.moved.len(),
        rooms.len(),
        settled.unknown
    );
    Ok(())
}

/// 冷激活前后比较各进程的 `kxed_resident_active`，增加的那个进程就是房间 owner。
fn map_owners(client: &Client, cluster: &Cluster, rooms: &[String]) -> Result<()> {
    let mut owned = vec![0; cluster.nodes.len()];
    for room in rooms {
        let before: Vec<f64> = cluster
            .nodes
            .iter()
            .map(|node| active_rooms(client, node.http))
            .collect::<Result<_>>()?;
        // 全部进程 /readyz 200 之后，冷激活只剩一轮 release 握手，框架在一次调用内重试完成。
        ensure!(
            client.snapshot(cluster.nodes[0].http, room)?.is_some(),
            "{room}: the first call after /readyz 200 returned 503"
        );
        let after: Vec<f64> = cluster
            .nodes
            .iter()
            .map(|node| active_rooms(client, node.http))
            .collect::<Result<_>>()?;
        let grew: Vec<usize> = (0..before.len())
            .filter(|index| after[*index] > before[*index])
            .collect();
        ensure!(
            grew.len() == 1,
            "{room}: activation counted on nodes {grew:?}"
        );
        owned[grew[0]] += 1;
    }
    println!("C2 N=3 owners rooms_per_node={owned:?}");
    Ok(())
}

/// 共享库里的持久 Task 由任一进程领取，`started` 记在领取方，领取者再按亲和转发回 owner：
/// 转发必须全部执行成功；给了 `rooms` 时全集群开始的结算数恰好等于房间数，即每个回合只有一个结算 Task。
fn check_affinity(
    before: &[(usize, f64, f64)],
    after: &[(usize, f64, f64)],
    rooms: Option<usize>,
) -> Result<()> {
    let mut started = 0.0;
    for ((index, failed_before, started_before), (_, failed_after, started_after)) in
        before.iter().zip(after)
    {
        ensure!(
            failed_after == failed_before,
            "node {index} had {} settlement forwards that did not execute on the room owner",
            failed_after - failed_before
        );
        started += started_after - started_before;
    }
    if let Some(rooms) = rooms {
        ensure!(
            started == rooms as f64,
            "cluster started {started} settlements for {rooms} sealed rounds"
        );
    }
    Ok(())
}

fn busiest(client: &Client, cluster: &Cluster) -> Result<usize> {
    let mut best = (0, -1.0);
    for node in cluster.nodes.iter().filter(|node| node.serving()) {
        let active = active_rooms(client, node.http)?;
        if active > best.1 {
            best = (node.index, active);
        }
    }
    Ok(best.0)
}

fn freeze(cluster: &mut Cluster, index: usize, duration: Duration) -> Result<()> {
    let pid = cluster.nodes[index].pid().expect("node runs");
    signal(pid, "-STOP")?;
    std::thread::sleep(duration);
    signal(pid, "-CONT")
}

pub(crate) fn signal(pid: u32, name: &str) -> Result<()> {
    support::run(Command::new("kill").args([name, &pid.to_string()]))
}

pub(crate) fn shutdown(cluster: &mut Cluster) -> Result<()> {
    for node in &mut cluster.nodes {
        if let Some(child) = node.child() {
            stop_cleanly(child, Duration::from_secs(20))?;
        }
    }
    Ok(())
}

pub(crate) fn session_key() -> Result<String> {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    let mut key = vec![0; 64];
    getrandom::fill(&mut key).map_err(|_| anyhow::anyhow!("system randomness unavailable"))?;
    Ok(STANDARD.encode(key))
}
