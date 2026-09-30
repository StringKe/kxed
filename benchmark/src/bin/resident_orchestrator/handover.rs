//! R9：优雅交接。SIGTERM 当前 owner 的同时对同一个 key 持续调用，接任者必须
//! 经接管握手从旧 owner 拿到明确结论（`released` / `absent`）而不是干等租约过期，
//! 调用方全程只应看到成功或可重试的 `Unavailable`。

use super::http::{self, Outcome};
use super::ledger::Ledger;
use super::phases::{self, ROOM};
use super::probe;
use super::process::{signal, wait_exit, Node};
use std::time::{Duration, Instant};

/// 优雅停机不应制造 Timeout / Interrupted。留 4 次余量给一次 mesh session 拆除
/// 与一次重路由，超过这个数说明交接过程里有调用真的悬在半路。
const MAX_UNKNOWN: u32 = 4;

/// 交接判定为完成需要接任者连续答完的调用次数。
const SETTLED_CALLS: u32 = 6;

#[derive(Default)]
struct Tally {
    ok: u32,
    unavailable: u32,
    unknown: u32,
}

pub(super) async fn graceful(
    nodes: &mut [Node],
    ledger: &mut Ledger,
    owner: u32,
) -> Result<(), String> {
    let leaving = phases::node_by_pid(nodes, owner)?;
    let others: Vec<usize> = (0..nodes.len()).filter(|index| *index != leaving).collect();
    let mut base = Vec::with_capacity(others.len());
    for index in &others {
        base.push(probe::baseline(&nodes[*index], &probe::CLAIM_SERIES).await?);
    }
    signal(owner, "-TERM").await?;
    let sent_at = Instant::now();
    let (tally, successor) = drive(nodes, ledger, &others, owner).await?;
    let handover_ms = sent_at.elapsed().as_millis();
    wait_exit(&mut nodes[leaving], Duration::from_secs(20)).await?;

    let taker = phases::node_by_pid(nodes, successor)?;
    let slot = others
        .iter()
        .position(|index| *index == taker)
        .ok_or("R9: the successor is not one of the surviving nodes")?;
    let now = probe::baseline(&nodes[taker], &probe::CLAIM_SERIES).await?;
    let released = now[0] - base[slot][0];
    let absent = now[1] - base[slot][1];
    let lease_wait = now[2] - base[slot][2];
    // 计数器按前任逐个记账，存活的第三个进程也会贡献一次 absent；存活进程不会走到 lease_wait，
    // 因此 lease_wait 为 0 且握手完成，才证明旧 owner 本人答了 released 或 absent。
    if lease_wait > 0.0 || released + absent < 1.0 {
        return Err(format!(
            "R9: the old owner did not answer the release handshake conclusively (released {released} absent {absent} lease_wait {lease_wait})"
        ));
    }
    if tally.unknown > MAX_UNKNOWN {
        return Err(format!(
            "R9: {} calls ended with an unknown result during the handover, the budget is {MAX_UNKNOWN}",
            tally.unknown
        ));
    }
    println!(
        "R9 handover={handover_ms}ms exit=0 successor={successor} ok={} unavailable={} unknown={} released={released} absent={absent} lease_wait={lease_wait} calls={}",
        tally.ok,
        tally.unavailable,
        tally.unknown,
        ledger.calls()
    );
    Ok(())
}

/// SIGTERM 之后持续轮询存活进程。旧 owner 在排空期间继续应答是合法的；接任者
/// 一旦出现，旧 owner 就不能再答，否则同一时刻存在两个执行者。
async fn drive(
    nodes: &[Node],
    ledger: &mut Ledger,
    others: &[usize],
    owner: u32,
) -> Result<(Tally, u32), String> {
    let deadline = Instant::now() + Duration::from_secs(25);
    let mut tally = Tally::default();
    let mut successor = None;
    let mut settled = 0u32;
    for turn in 0.. {
        let node = &nodes[others[turn % others.len()]];
        let outcome = http::increment(node.http, ROOM).await;
        match classify(outcome)
            .map_err(|kind| format!("R9: node {} {kind} during the handover", node.index))?
        {
            Outcome::Reply(reply) => {
                ledger.record("R9", reply)?;
                tally.ok += 1;
                match successor {
                    Some(pid) if pid == reply.pid => settled += 1,
                    Some(pid) => {
                        return Err(format!(
                            "R9: two executors during the handover: {pid} and {}",
                            reply.pid
                        ))
                    }
                    None if reply.pid != owner => {
                        successor = Some(reply.pid);
                        settled = 1;
                    }
                    None => {}
                }
            }
            Outcome::Status(503) => tally.unavailable += 1,
            Outcome::Status(504) | Outcome::Status(502) => {
                ledger.unknown();
                tally.unknown += 1;
            }
            Outcome::Status(_) | Outcome::Unreachable | Outcome::Lost => {
                unreachable!("classify admits only replies, 503, 504 and 502")
            }
        }
        if settled >= SETTLED_CALLS {
            break;
        }
        if Instant::now() >= deadline {
            return Err("R9: the handover did not settle before the deadline".into());
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let successor = successor.ok_or("R9: nobody took over from the terminated owner")?;
    Ok((tally, successor))
}

/// 调用只发给没收到 SIGTERM 的进程，连不上、响应超时或畸形应答都不是交接允许的结局。
fn classify(outcome: Outcome) -> Result<Outcome, String> {
    match outcome {
        Outcome::Reply(_) | Outcome::Status(502..=504) => Ok(outcome),
        Outcome::Unreachable | Outcome::Lost => Err("did not answer".into()),
        Outcome::Status(other) => Err(format!("answered HTTP {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::classify;
    use crate::http::{CounterReply, Outcome};

    #[test]
    fn replies_and_the_documented_statuses_are_admitted() {
        let reply = Outcome::Reply(CounterReply {
            pid: 7,
            value: 1,
            fence: 1,
        });
        for outcome in [
            reply,
            Outcome::Status(503),
            Outcome::Status(504),
            Outcome::Status(502),
        ] {
            assert_eq!(classify(outcome), Ok(outcome));
        }
    }

    #[test]
    fn a_surviving_node_that_cannot_answer_fails_the_handover() {
        assert!(classify(Outcome::Unreachable).is_err());
    }

    #[test]
    fn any_other_status_fails_the_handover() {
        assert!(classify(Outcome::Status(500)).is_err());
    }
}
