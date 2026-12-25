//! T-DS：三个 App 共享同一数据源，只切断进程 2 与数据源之间的 TCP，进程 2 的 Fabric 与其余两个进程保持正常。
//! 判据：接管前前任 handler 已被撤销、每个 TaskId 只有一次已提交的外部副作用、终态来自接管方且恢复后不变、进程 2 不重启即可重新使用数据源。
//! 时序与判据说明见 docs/maintainers/RELIABILITY.md 的 T-DS 一节。

mod endpoint;
pub mod events;
pub mod handler;
pub mod ledger;
mod monitor;
mod verdict;

use super::exercise::{self, Case};
use super::fixture::Fixture;
use super::process::Node;
use super::{report, worker};
use events::{Event, Kind};
use kxed_bench::launch::Launcher;
use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::time::Duration;

pub const LABEL: &str = "TASK_DATASOURCE_PARTITION";
pub const LEDGER_ENV: &str = "KXED_BENCH_TASK_LEDGER";
pub const CONNECT_TIMEOUT_ENV: &str = "KXED_BENCH_TASK_CONNECT_TIMEOUT";
/// Redis/Valkey 客户端在 Linux 上把 `TCP_USER_TIMEOUT` 设为 `connect_timeout`；进程 2 取得长于切断，切断期间写进连接的结算由内核在恢复后重传送达，而不是随连接中止被丢弃。
const STRETCHED_CONNECT_MS: u64 = 30_000;
pub const NODES: usize = 3;
pub const LEASE_MS: u64 = 3_000;
const ISOLATED: usize = 2;
/// handler 持有执行槽两个租期：切断后前任 handler 在一个租期内被撤销，走不到账本写入。
const HOLD_MS: u64 = 2 * LEASE_MS;
/// 不写账本的那批只持有半个租期：在切断生效之后、租约失效之前返回，终态提交卡在断开的连接上。
const LATE_HOLD_MS: u64 = LEASE_MS / 2;
const TASKS: u64 = 8;
/// 切断约 9s，重传退避在 6.2s 后翻到 12.6s 与 25.4s；留到第二次之后。
const DELIVERY_LIMIT: Duration = Duration::from_secs(40);

/// 实例与控制器按墙钟时间戳比较先后，误差必须远小于前任 handler 撤销到接管开始的最小间隔（docker 放置实测约 70ms）。
/// docker 的容器共用一个内核时钟，ssh 的各主机由控制器实测。
const MAX_CLOCK_ERROR: Duration = Duration::from_millis(20);

pub fn unsupported(launcher: &Launcher) -> Option<String> {
    if !matches!(launcher.kind(), "docker" | "ssh") {
        return Some("datasource partition compares handler wall clocks across instances and needs the docker or ssh launcher".into());
    }
    if let Some(reason) = launcher.partition_unsupported() {
        return Some(reason);
    }
    match launcher.clock_error_bound() {
        Ok(bound) if bound <= MAX_CLOCK_ERROR => {
            println!("{LABEL} clock_error_bound_micros={}", bound.as_micros());
            None
        }
        Ok(bound) => Some(format!(
            "host clocks differ from the controller by up to {bound:?}, more than {MAX_CLOCK_ERROR:?}; synchronize them with NTP"
        )),
        Err(error) => Some(format!("could not measure the host clock offsets: {error}")),
    }
}

pub fn connect_timeout_ms(url: &str, index: usize) -> Option<u64> {
    (index == ISOLATED && matches!(crate::fixture::backend(url), "redis" | "valkey"))
        .then_some(STRETCHED_CONNECT_MS)
}

pub fn endpoint(url: &str) -> Result<SocketAddr, String> {
    endpoint::parse(url)
}

pub struct Scenario<'a> {
    pub launcher: &'a Launcher,
    pub url: &'a str,
    pub endpoint: SocketAddr,
    pub fixture: &'a Fixture,
    pub ledger: &'a ledger::Store,
}

impl Scenario<'_> {
    pub async fn run(&self, nodes: &mut Vec<Node>, case: Case) -> Result<(), String> {
        let monitor = monitor::Monitor::start(self.url, self.endpoint).await?;
        let pids = exercise::launch(self.launcher, self.url, self.fixture, nodes, case).await?;
        let ids = nodes[ISOLATED].ledger_submit(TASKS, HOLD_MS, true).await?;
        let late_ids = nodes[ISOLATED]
            .ledger_submit(TASKS, LATE_HOLD_MS, false)
            .await?;
        held(&mut nodes[ISOLATED], &ids).await?;
        let cut_requested = events::now_micros();
        let cut = self
            .launcher
            .isolate_endpoint(ISOLATED, Some(self.endpoint));
        let cut_applied = events::now_micros();
        let outcomes = match cut {
            Ok(()) => match nodes[0].ledger_outcomes(&ids).await {
                Ok(outcomes) => nodes[0]
                    .ledger_outcomes(&late_ids)
                    .await
                    .map(|late| (outcomes, late)),
                Err(error) => Err(error),
            },
            Err(error) => Err(format!("cut datasource: {error}")),
        };
        let heal_requested = events::now_micros();
        let healed = self.launcher.isolate_endpoint(ISOLATED, None);
        let healed_at = events::now_micros();
        let (outcomes, late_outcomes) = outcomes?;
        healed.map_err(|error| format!("heal datasource: {error}"))?;
        for (sequence, settled) in outcomes.iter().enumerate() {
            if settled.sequence != sequence as u64 {
                return Err(format!(
                    "ledger Task {} returned sequence {}",
                    settled.task, settled.sequence
                ));
            }
        }
        let isolated_pid = nodes[ISOLATED].pid;
        let errors = nodes[ISOLATED].storage_errors().await?;
        if !errors
            .iter()
            .any(|(operation, count)| operation == "renew" && *count > 0)
        {
            return Err(format!(
                "isolated instance recorded no renew failure; the cut did not reach its Task store: {errors:?}"
            ));
        }
        // 同一进程不重启再次提交并读回结果，证明它的 Task 存储连接已恢复。
        let warmup = nodes[ISOLATED].measure("warmup").await?;
        let none = BTreeSet::new();
        report::verify(
            &warmup,
            worker::WARMUP,
            case.warmup_checksum,
            &pids,
            &none,
            &none,
        )
        .map_err(|error| format!("isolated instance after heal: {error}"))?;
        // 切断期间写进连接的前序续租、检查点或结算在恢复后才到达存储：Redis/Valkey 等 MONITOR 看到结算送达，SQL 后端看不到送达，留一个租期让它们落地后再读终态与账本。
        let delivered = match &monitor {
            Some(monitor) => {
                let client = self.launcher.host(ISOLATED)?;
                Some(late_delivery(monitor, client, &late_ids, heal_requested).await?)
            }
            None => {
                tokio::time::sleep(Duration::from_millis(LEASE_MS)).await;
                None
            }
        };
        if nodes[0].ledger_outcomes(&ids).await? != outcomes
            || nodes[0].ledger_outcomes(&late_ids).await? != late_outcomes
        {
            return Err("a settled ledger Task changed after the datasource healed".into());
        }
        let mut events = Vec::with_capacity(nodes.len());
        for node in nodes.iter_mut() {
            events.push((node.pid, node.ledger_events().await?));
        }
        precondition(&events, isolated_pid, cut_applied)?;
        let rows = self.ledger.rows().await?;
        let summary = verdict::check(&verdict::Evidence {
            isolated_pid,
            cut_requested_micros: cut_requested,
            cut_applied_micros: cut_applied,
            healed_micros: healed_at,
            ids: &ids,
            events: &events,
            outcomes: &outcomes,
            rows: &rows,
        })?;
        let late_finishes = verdict::late::check(&verdict::late::Late {
            isolated_pid,
            cut_applied_micros: cut_applied,
            healed_micros: healed_at,
            ids: &late_ids,
            events: &events,
            outcomes: &late_outcomes,
        })?;
        println!(
            "{LABEL} {}",
            kxed::serde_json::json!({
                "isolated_pid": isolated_pid, "datasource": self.endpoint.to_string(),
                "lease_ms": LEASE_MS, "hold_ms": HOLD_MS, "tasks": ids.len(),
                "stranded": summary.stranded, "late_finishes": late_finishes,
                "cut_apply_micros": cut_applied - cut_requested,
                "partition_micros": healed_at - cut_applied,
                "max_revoke_after_cut_micros": summary.max_revoke_after_cut_micros,
                "min_handover_gap_micros": summary.min_handover_gap_micros,
                "isolated_storage_errors": errors,
                "late_finish_deliveries": delivered.as_ref().map(|(count, _)| count),
                "first_late_finish": delivered.map(|(_, first)| first),
            })
        );
        exercise::wait_cluster(nodes, NODES).await?;
        println!("{LABEL} healed=true");
        Ok(())
    }
}

/// 进程 2 开始执行写账本的那批任务后再切断，不写账本那批开始了不算：判据第 1 条只认前者。
/// 执行槽一空出来就由其余进程接手，接管时刻才贴近租期边界。
async fn held(node: &mut Node, ids: &[String]) -> Result<(), String> {
    tokio::time::timeout(Duration::from_millis(LEASE_MS), async {
        loop {
            if node
                .ledger_events()
                .await?
                .iter()
                .any(|event| event.kind == Kind::Started && ids.contains(&event.task))
            {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .map_err(|_| {
        "isolated instance did not start any of its own ledger Tasks within one lease".to_string()
    })?
}

/// 等进程 2 在切断期间发出的结算在恢复后送达服务器；TCP 重传退避使送达晚于恢复数秒。
async fn late_delivery(
    monitor: &monitor::Monitor,
    client: std::net::IpAddr,
    late_ids: &[String],
    heal_requested: u64,
) -> Result<(usize, kxed::serde_json::Value), String> {
    let late =
        |entry: &monitor::Received| entry.client == client && entry.at_micros >= heal_requested;
    let waited = tokio::time::timeout(DELIVERY_LIMIT, async {
        loop {
            let finishes = monitor.commands("finish", late_ids);
            if finishes.iter().any(late) {
                return finishes;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    let finishes = waited.map_err(|_| {
        format!("harness: no finish the isolated instance sent during the cut reached the datasource within {DELIVERY_LIMIT:?} after the heal")
    })?;
    let delivered: Vec<_> = finishes.iter().filter(|entry| late(entry)).collect();
    for entry in &delivered {
        stale(entry, &finishes)?;
    }
    let first = delivered[0];
    let line: String = first.line.chars().take(400).collect();
    Ok((
        delivered.len(),
        kxed::serde_json::json!({"after_heal_micros": first.at_micros.saturating_sub(heal_requested), "client": first.client.to_string(), "command": line}),
    ))
}

/// 迟到的结算带的是前任租约：同一 Task 先由另一个客户端以另一份租约结算，送达服务器的时刻早于它。
fn stale(late: &monitor::Received, finishes: &[monitor::Received]) -> Result<(), String> {
    let lease = late
        .lease()
        .ok_or_else(|| format!("late finish carries no lease: {}", late.line))?;
    let settled = finishes
        .iter()
        .filter(|entry| entry.client != late.client && entry.at_micros < late.at_micros)
        .filter_map(monitor::Received::lease)
        .rfind(|settled| settled.id == lease.id)
        .ok_or_else(|| {
            format!(
                "Task {}: no takeover finish reached the datasource before the late one",
                lease.id
            )
        })?;
    if settled == lease {
        return Err(format!(
            "Task {}: the late finish carries the lease the takeover settled with: {lease:?}",
            lease.id
        ));
    }
    Ok(())
}

/// 场景前提而非框架判据：切断生效时进程 2 的 handler 还没走到副作用，否则账本里会有切断前合法写下的一行。
fn precondition(
    events: &[(u32, Vec<Event>)],
    isolated_pid: u32,
    cut_applied: u64,
) -> Result<(), String> {
    let early = events
        .iter()
        .filter(|(pid, _)| *pid == isolated_pid)
        .flat_map(|(_, events)| events)
        .find(|event| event.kind == Kind::SideEffect && event.at_micros < cut_applied);
    match early {
        Some(event) => Err(format!(
            "harness: the cut took effect after an isolated handler reached its side effect ({event:?}); HOLD_MS leaves too little room"
        )),
        None => Ok(()),
    }
}
