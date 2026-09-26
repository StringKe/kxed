//! R7：SIGCONT 越权检测。owner 在一次长 handler 里被冻结，接管方只激活、只读不写，
//! 之后放它回来。旧 owner 迟到的写入必须被接管方 activate 时的 fencing 写挡在存储
//! CAS 之外，已排队但还没执行的 envelope 不能再跑一遍 handler。

use super::http::{self, Outcome};
use super::ledger::Ledger;
use super::phases::{self, ROOM};
use super::probe;
use super::process::{signal, Node};
use std::path::Path;
use std::time::{Duration, Instant};

/// 慢调用的硬上限：正常路径由 orchestrator 写放行文件结束，走到上限说明放行
/// 没生效，此时让进程自己解开而不是把整条门禁挂死。
const BLOCK_CAP_MILLIS: u64 = 60_000;

/// 读超时留在硬上限之外只为把连接挂到 handler 结束。冻结跨过 `call_timeout`
/// 之后 `call_local` 必然先把这次慢调用判成 Timeout 返回 504，handler 有没有跑
/// 完、迟到写入有没有被拒，证据来自 `/probe` 与 `/stored`，不是这次 HTTP 结果。
const BLOCK_READ: Duration = Duration::from_secs(90);

pub(super) async fn late_write(
    nodes: &[Node],
    ledger: &mut Ledger,
    store: &Path,
) -> Result<u32, String> {
    // 归属在上一阶段的成员变动之后可能已经换人，owner 必须现问一次而不是沿用
    // 上一阶段的结论，否则慢调用会被转发走，冻结的就不是真正的执行者。
    let owner = phases::call_until_ok(
        &nodes[0],
        ledger,
        "R7",
        Instant::now() + Duration::from_secs(20),
    )
    .await?
    .pid;
    let frozen = phases::node_by_pid(nodes, owner)?;
    let addr = nodes[frozen].http;
    let base = probe::snapshot(&nodes[frozen]).await?;
    let marks =
        probe::baseline(&nodes[frozen], &[probe::LEASE_TEARDOWN, probe::SUPERSEDED]).await?;

    let slow =
        tokio::spawn(async move { http::block(addr, ROOM, BLOCK_CAP_MILLIS, BLOCK_READ).await });
    wait_probe(&nodes[frozen], "entered the blocking handler", |seen| {
        seen.entered > base.entered
    })
    .await?;
    let queued = tokio::spawn(async move { http::increment(addr, ROOM).await });
    // 慢调用占着 actor，排队调用在放行前不可能执行；这里只确认它已交给 Resident 再冻结。
    wait_probe(&nodes[frozen], "dispatched the queued call", |seen| {
        seen.dispatched >= base.dispatched + 2
    })
    .await?;

    signal(owner, "-STOP").await?;
    let frozen_at = Instant::now();
    let successor = takeover(nodes, ledger, frozen, owner).await?;
    let takeover_ms = frozen_at.elapsed().as_millis();
    let fenced = probe::stored(&nodes[phases::node_by_pid(nodes, successor.pid)?], ROOM).await?;
    if fenced.fence < successor.fence {
        return Err(format!(
            "R7: the successor activated with fence {} but the store still holds fence {}; activate must raise it before the predecessor can write late",
            successor.fence, fenced.fence
        ));
    }

    signal(owner, "-CONT").await?;
    probe::wait_at_least(
        &nodes[frozen],
        probe::LEASE_TEARDOWN,
        marks[0] + 1.0,
        Duration::from_secs(25),
    )
    .await?;
    // 放行之前 owner 还卡在 teardown 里：租约不会续，`route()` 只能给
    // `Unavailable`，这是「恢复后的旧 owner 不再自认 owner」的确定性窗口。
    let refused = http::increment(addr, ROOM).await;
    let release = store.join(format!("{ROOM}.release"));
    std::fs::write(release, b"go").map_err(|error| error.to_string())?;
    let slow = join(slow, "R7 slow call").await?;
    let queued = join(queued, "R7 queued call").await?;
    // 迟到写入被 CAS 拒绝后业务调用 `supersede()`，实体必须以 `Superseded` 停用，否则陈旧实例还留在表里。
    probe::wait_at_least(
        &nodes[frozen],
        probe::SUPERSEDED,
        marks[1] + 1.0,
        Duration::from_secs(20),
    )
    .await?;
    let seen = Seen {
        base,
        slow,
        queued,
        refused,
    };
    verdict(
        nodes,
        ledger,
        frozen,
        owner,
        seen,
        takeover_ms,
        successor.pid,
    )
    .await
}

/// 本阶段全部外部观测：进入冻结前的进程探针，以及三次不该成功的调用结局。
struct Seen {
    base: http::Probe,
    slow: Outcome,
    queued: Outcome,
    refused: Outcome,
}

/// 接任者只经只读调用激活：存储里的 fence 只能由 activate 的 fencing 写抬高。
async fn takeover(
    nodes: &[Node],
    ledger: &mut Ledger,
    frozen: usize,
    owner: u32,
) -> Result<http::CounterReply, String> {
    let others: Vec<usize> = (0..nodes.len()).filter(|index| *index != frozen).collect();
    let deadline = Instant::now() + Duration::from_secs(25);
    let mut successor: Option<http::CounterReply> = None;
    for turn in 0..6 {
        let node = &nodes[others[turn % others.len()]];
        let reply = read_until_ok(node, deadline).await?;
        ledger.observe("R7", reply)?;
        if reply.pid == owner {
            return Err("R7: the frozen owner answered a call".into());
        }
        match successor {
            None => successor = Some(reply),
            Some(first) if first.pid != reply.pid => {
                return Err(format!(
                    "R7: two executors after freeze: {} and {}",
                    first.pid, reply.pid
                ))
            }
            Some(_) => {}
        }
    }
    successor.ok_or_else(|| "R7: no successor took over".into())
}

/// 只读调用不改存储，504/502 也不会让计数跳号，503 与连不上都按可重试处理。
async fn read_until_ok(node: &Node, deadline: Instant) -> Result<http::CounterReply, String> {
    loop {
        match http::read(node.http, ROOM).await {
            Outcome::Reply(reply) => return Ok(reply),
            Outcome::Status(502..=504) | Outcome::Unreachable | Outcome::Lost => {}
            Outcome::Status(other) => {
                return Err(format!(
                    "R7: node {} answered a read with HTTP {other}",
                    node.index
                ))
            }
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "R7: node {} did not answer a read before the deadline",
                node.index
            ));
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

async fn verdict(
    nodes: &[Node],
    ledger: &mut Ledger,
    frozen: usize,
    owner: u32,
    seen: Seen,
    takeover_ms: u128,
    successor: u32,
) -> Result<u32, String> {
    absorb(seen.slow, owner, ledger, "slow call")?;
    absorb(seen.queued, owner, ledger, "queued call")?;
    absorb(seen.refused, owner, ledger, "post-resume call")?;
    let after = probe::snapshot(&nodes[frozen]).await?;
    let entered = after.entered - seen.base.entered;
    let rejected = after.rejected - seen.base.rejected;
    if entered != 1 {
        return Err(format!(
            "R7: the resumed owner ran {entered} handlers; only the call already in flight may run, a queued envelope must answer Unavailable without executing"
        ));
    }
    if rejected < 1 {
        return Err("R7: the resumed owner never had a write rejected by the fence CAS".into());
    }
    let stored = probe::stored(&nodes[frozen], ROOM).await?;
    if stored.value < ledger.calls() || stored.fence < ledger.fence() {
        return Err(format!(
            "R7: store regressed to value {} fence {} after the ledger saw value {} fence {}",
            stored.value,
            stored.fence,
            ledger.calls(),
            ledger.fence()
        ));
    }
    // 恢复后的 HRW 候选集与冻结前相同，旧 owner 重新赢回这个 key 是合法的。
    // 账本的 fence 单调判据负责区分「重新激活」与「复用陈旧实例」。
    let reply = phases::call_until_ok(
        &nodes[frozen],
        ledger,
        "R7",
        Instant::now() + Duration::from_secs(30),
    )
    .await?;
    println!(
        "R7 takeover={takeover_ms}ms successor={successor} handlers={entered} cas_rejected={rejected} refused={:?} stored={}/{} owner={} calls={}",
        seen.refused,
        stored.value,
        stored.fence,
        reply.pid,
        ledger.calls()
    );
    Ok(reply.pid)
}

/// 三次不该由旧 owner 完成的调用。旧 owner 自己答成功是失败；被转发到接任者
/// 而成功必须记进账本，否则后续调用会在账本上凭空多出一个空洞；结果未知按
/// 未知记，账本据此允许一次等量跳号。
fn absorb(outcome: Outcome, owner: u32, ledger: &mut Ledger, what: &str) -> Result<(), String> {
    match outcome {
        Outcome::Reply(reply) if reply.pid == owner => Err(format!(
            "R7: the resumed owner completed a {what} with value {} fence {}",
            reply.value, reply.fence
        )),
        Outcome::Reply(reply) => ledger.record("R7", reply),
        Outcome::Status(504) | Outcome::Status(502) | Outcome::Lost => {
            ledger.unknown();
            Ok(())
        }
        _ => Ok(()),
    }
}

async fn wait_probe(
    node: &Node,
    what: &str,
    reached: impl Fn(&http::Probe) -> bool,
) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Ok(snapshot) = probe::snapshot(node).await {
            if reached(&snapshot) {
                return Ok(());
            }
        }
        if Instant::now() >= deadline {
            return Err(format!("R7: node {} never {what}", node.index));
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

async fn join(handle: tokio::task::JoinHandle<Outcome>, what: &str) -> Result<Outcome, String> {
    handle
        .await
        .map_err(|error| format!("{what} task failed: {error}"))
}
