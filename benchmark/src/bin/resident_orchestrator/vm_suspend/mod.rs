//! R15：hypervisor 暂停 owner 所在的整台虚拟机。guest 内核时钟与全部进程一起冻结，其余两台接管并写入后恢复，恢复后每 50ms 观察前任 owner 的租约回收、是否还在应答，以及账本与 fence CAS 是否保持单一执行者。

mod observe;

use crate::ledger::Ledger;
use crate::phases::{call_until_ok, node_by_pid, steady_state, ROOM};
use crate::process::{self, Settings, TempWorkspace};
use crate::{launch, probe, NODES};
use kxed_bench::launch::Launcher;
use observe::Observation;
use std::time::{Duration, Instant};

/// 暂停必须长过租约与接管跨度，其余进程才有时间接管并写入；6s 覆盖 `lease_duration` 加 `takeover_window` 并留足余量。
const SUSPENDED: Duration = Duration::from_secs(6);
const LABEL: &str = "VM_SUSPEND";

pub(super) async fn run(launcher: &Launcher, temp: &TempWorkspace) -> Result<(), String> {
    if let Some(reason) = launcher.suspend_unsupported() {
        println!("{LABEL}=SKIP {reason}");
        return Ok(());
    }
    let bin = process::node_bin()?;
    let cluster_id = format!(
        "kxed-vm-suspend-{}-{}",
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
        explicit_identity: true,
    };
    let nodes = launch(&settings, NODES).await?;
    let mut ledger = Ledger::new();
    let owner = steady_state(&nodes, &mut ledger).await?;
    let frozen = node_by_pid(&nodes, owner)?;
    let before = (probe::snapshot(&nodes[frozen]).await?, Instant::now());

    launcher.suspend_machine(frozen)?;
    let stopped_at = Instant::now();
    let others: Vec<usize> = (0..nodes.len()).filter(|index| *index != frozen).collect();
    let mut successor = None;
    for turn in 0.. {
        if stopped_at.elapsed() >= SUSPENDED {
            break;
        }
        let node = &nodes[others[turn % others.len()]];
        let deadline = Instant::now() + Duration::from_secs(20);
        let reply = call_until_ok(node, &mut ledger, "R15", deadline).await?;
        if reply.pid == owner {
            return Err("R15: the suspended owner answered a call".into());
        }
        if *successor.get_or_insert(reply.pid) != reply.pid {
            return Err("R15: two executors while the owner was suspended".into());
        }
    }
    successor.ok_or("R15: nobody took over while the owner was suspended")?;
    let suspended_for = stopped_at.elapsed();

    launcher.resume_machine(frozen)?;
    let resumed_at = Instant::now();
    let observation = Observation::watch(&nodes[frozen], &mut ledger, resumed_at).await?;
    let first = observation
        .first_probe()
        .ok_or("R15: the resumed node never answered /probe")?;
    let last = probe::snapshot(&nodes[frozen]).await?;
    let stored = probe::stored(&nodes[others[0]], ROOM).await?;
    println!(
        "{LABEL}_RESULT {}",
        observation.report(before, (first, last), suspended_for, stored)
    );
    observation.verdict()?;
    println!("{LABEL} PASS");
    Ok(())
}
