//! `--faults`：执行进程在调用途中被 SIGKILL 或 SIGSTOP 时，调用方按 Result dispatch 的错误分类在期限内得到错误。
//! 判据见 docs/maintainers/RELIABILITY.md 的 D-F 一节。

use super::process::Node;
use super::protocol::{Command, Outcome, Reply};
use kxed::serde_json::json;
use kxed_bench::launch::{Launcher, ports, signal};
use std::time::{Duration, Instant};

const EXECUTOR: usize = 0;
const CALLER: usize = 1;
const TIMEOUT_MS: u64 = 3_000;
const CALLS: u64 = 8;
/// 调用方期限之外留给调度与控制 IPC 的余量。
const SLACK: Duration = Duration::from_secs(1);
/// 故障后探测调用收敛到预期结局的上限：成员表摘除与恢复都要在这之内完成。
const SETTLE: Duration = Duration::from_secs(30);

#[derive(Clone, Copy)]
enum Fault {
    Kill,
    Stop,
}

impl Fault {
    fn name(self) -> &'static str {
        match self {
            Fault::Kill => "sigkill",
            Fault::Stop => "sigstop",
        }
    }
}

pub async fn run(launcher: &Launcher) -> Result<(), String> {
    println!(
        "DISPATCH_FAULT_CONFIG {}",
        json!({
            "nodes": 2, "executor_index": EXECUTOR, "caller_index": CALLER, "dispatch_timeout_ms": TIMEOUT_MS,
            "held_calls": CALLS, "slack_ms": SLACK.as_millis() as u64, "settle_ms": SETTLE.as_millis() as u64,
            "launcher": launcher.kind(), "launcher_settings": launcher.settings(), "instances": launcher.instances(2)?,
        })
    );
    for fault in [Fault::Kill, Fault::Stop] {
        run_fault(launcher, fault).await?;
    }
    println!("DISPATCH_FAULTS PASS");
    Ok(())
}

async fn run_fault(launcher: &Launcher, fault: Fault) -> Result<(), String> {
    let reservations = (0..2)
        .map(|index| launcher.reserve_udp(index, ports::GOSSIP))
        .collect::<Result<Vec<_>, _>>()?;
    let addresses: Vec<_> = reservations
        .iter()
        .map(|reservation| reservation.address.to_string())
        .collect();
    let namespace = format!("dispatch-fault-{}", uuid::Uuid::new_v4().simple());
    let mut nodes = Vec::with_capacity(2);
    let mut killed = false;
    let result = async {
        for (index, reservation) in reservations.into_iter().enumerate() {
            drop(reservation);
            let settings = [
                ("KXED_BENCH_DISPATCH_EXECUTORS", "1".to_owned()),
                ("KXED_BENCH_DISPATCH_EXECUTE", (index == EXECUTOR).to_string()),
                ("KXED_BENCH_DISPATCH_TIMEOUT", format!("{TIMEOUT_MS}ms")),
            ];
            nodes.push(Node::spawn(launcher, &namespace, &addresses, index, 1, &settings)?);
        }
        for node in &mut nodes {
            node.ready().await?;
        }
        super::converge(&mut nodes).await?;
        let executor = nodes[EXECUTOR].pid;
        let warm = probe(&mut nodes[CALLER]).await?;
        if warm.pid != Some(executor) {
            return Err(format!("{}: warm-up call did not run on the executor: {warm:?}", fault.name()));
        }
        match nodes[CALLER].request(&Command::Hold { count: CALLS }).await? {
            Reply::Holding => {}
            reply => return Err(format!("hold: {reply:?}")),
        }
        wait_held(&mut nodes[EXECUTOR]).await?;
        let injected = Instant::now();
        match fault {
            Fault::Kill => {
                signal(executor, "-KILL")?;
                killed = true;
            }
            Fault::Stop => signal(executor, "-STOP")?,
        }
        let outcomes = match nodes[CALLER].request(&Command::Outcomes).await? {
            Reply::Outcomes(outcomes) => outcomes,
            reply => return Err(format!("outcomes: {reply:?}")),
        };
        let in_flight_after_fault_ms = injected.elapsed().as_millis() as u64;
        in_flight(fault, &outcomes)?;
        let frozen = match fault {
            Fault::Kill => None,
            Fault::Stop => {
                let frozen = probe(&mut nodes[CALLER]).await?;
                bounded(fault, "probe while frozen", &frozen)?;
                if frozen.code.is_none() {
                    return Err(format!("sigstop: a frozen executor answered a call: {frozen:?}"));
                }
                signal(executor, "-CONT")?;
                Some(frozen)
            }
        };
        let resumed = Instant::now();
        let (probes, settled) = settle(&mut nodes[CALLER], fault, executor).await?;
        let mut codes = std::collections::BTreeMap::<String, u64>::new();
        for outcome in &outcomes {
            *codes.entry(outcome.code.clone().unwrap_or_default()).or_default() += 1;
        }
        println!(
            "DISPATCH_FAULT {}",
            json!({
                "fault": fault.name(), "executor_pid": executor, "in_flight": outcomes.len(), "in_flight_codes": codes,
                "max_in_flight_elapsed_ms": outcomes.iter().map(|outcome| outcome.elapsed_micros / 1000).max(),
                "in_flight_returned_after_fault_ms": in_flight_after_fault_ms,
                "frozen_probe": frozen.map(|outcome| json!({"code": outcome.code, "class": outcome.class, "elapsed_ms": outcome.elapsed_micros / 1000})),
                "settle_probes": probes, "settle_ms": resumed.elapsed().as_millis() as u64,
                "settled": json!({"code": settled.code, "class": settled.class, "pid": settled.pid}),
            })
        );
        Ok(())
    }
    .await;
    let mut errors = result.err().into_iter().collect::<Vec<_>>();
    for (index, node) in nodes.iter_mut().enumerate() {
        let stopped = if index == EXECUTOR && killed {
            node.reap_killed().await
        } else {
            if index == EXECUTOR {
                let _ = signal(node.pid, "-CONT");
            }
            node.stop().await
        };
        if let Err(error) = stopped {
            errors.push(error);
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

async fn wait_held(node: &mut Node) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_millis(TIMEOUT_MS / 2);
    loop {
        match node.request(&Command::Held).await? {
            Reply::Held(held) if held == CALLS => return Ok(()),
            Reply::Held(_) if Instant::now() < deadline => {}
            reply => {
                return Err(format!(
                    "executor did not start every held call within half the dispatch timeout: {reply:?}"
                ));
            }
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

async fn probe(node: &mut Node) -> Result<Outcome, String> {
    match node.request(&Command::Probe).await? {
        Reply::Probed(outcome) => Ok(outcome),
        reply => Err(format!("probe: {reply:?}")),
    }
}

/// 每个调用都已交给执行方并进入函数体：结局只能是可能已执行（`Indeterminate`），不能报告确定未执行。
fn in_flight(fault: Fault, outcomes: &[Outcome]) -> Result<(), String> {
    if outcomes.len() as u64 != CALLS {
        return Err(format!(
            "{}: {} of {CALLS} held calls returned",
            fault.name(),
            outcomes.len()
        ));
    }
    for outcome in outcomes {
        bounded(fault, "in-flight call", outcome)?;
        let code = outcome.code.as_deref();
        if !matches!(code, Some("dispatch_interrupted" | "dispatch_timeout"))
            || outcome.class.as_deref() != Some("Indeterminate")
        {
            return Err(format!(
                "{}: an in-flight call must end as dispatch_interrupted or dispatch_timeout (Indeterminate): {outcome:?}",
                fault.name()
            ));
        }
    }
    Ok(())
}

/// 调用方期限是 `dispatch.timeout`：任何结局都要在期限加余量之内返回，且不是 `Settled`。
fn bounded(fault: Fault, what: &str, outcome: &Outcome) -> Result<(), String> {
    let limit = Duration::from_millis(TIMEOUT_MS) + SLACK;
    if Duration::from_micros(outcome.elapsed_micros) > limit {
        return Err(format!(
            "{}: {what} took longer than dispatch.timeout plus {SLACK:?}: {outcome:?}",
            fault.name()
        ));
    }
    if outcome.class.as_deref() == Some("Settled") {
        return Err(format!(
            "{}: {what} reported a settled failure: {outcome:?}",
            fault.name()
        ));
    }
    Ok(())
}

/// SIGKILL 后探测收敛到确定未执行（没有执行进程）；SIGCONT 后探测收敛到原执行进程成功应答。
async fn settle(caller: &mut Node, fault: Fault, executor: u32) -> Result<(u64, Outcome), String> {
    let started = Instant::now();
    let mut probes = 0;
    loop {
        let outcome = probe(caller).await?;
        probes += 1;
        bounded(fault, "probe after the fault", &outcome)?;
        let done = match fault {
            Fault::Kill if outcome.code.is_none() => {
                return Err(format!(
                    "sigkill: a call succeeded with no executor left: {outcome:?}"
                ));
            }
            Fault::Kill => outcome.class.as_deref() == Some("NotExecuted"),
            Fault::Stop => outcome.pid == Some(executor),
        };
        if done {
            return Ok((probes, outcome));
        }
        if started.elapsed() > SETTLE {
            return Err(format!(
                "{}: probes did not settle within {SETTLE:?}; last {outcome:?}",
                fault.name()
            ));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}
