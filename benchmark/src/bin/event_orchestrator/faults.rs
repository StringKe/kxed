use super::measurement::{reports, reset, verify, wait};
use super::process::Node;
use super::worker::Command;
use kxed_bench::launch::Launcher;
use std::time::{Duration, Instant};

pub async fn overload(nodes: &mut [Node], run: u64, payload_bytes: usize) -> Result<(), String> {
    let total = 512;
    reset(nodes, run, total, payload_bytes, true).await?;
    let before = reports(nodes).await?;
    let started = Instant::now();
    for first in (0..total).step_by(16) {
        if nodes[0]
            .publish(&Command::Emit {
                run,
                first,
                count: 16,
                payload_bytes,
            })
            .await?
            != (16, 0)
        {
            return Err("slow-listener experiment rejected the publisher".into());
        }
        wait(nodes, (first + 16) as usize, false).await?;
    }
    let fast_seconds = started.elapsed().as_secs_f64();
    for report in reports(nodes).await? {
        if report.counts.delivered != [total as usize, 0] || report.counts.in_flight_bytes == 0 {
            return Err(format!(
                "blocked subscriber was not isolated: {:?}",
                report.counts
            ));
        }
    }
    futures_util::future::try_join_all(nodes.iter_mut().map(|node| node.ok(&Command::Release)))
        .await?;
    let command = Command::Wait {
        first: total as usize,
        second: 0,
        settled: true,
    };
    let states =
        futures_util::future::try_join_all(nodes.iter_mut().map(|node| node.state(&command)))
            .await?;
    let mut losses = 0;
    for (state, old) in states.iter().zip(&before) {
        let dropped = state.dropped - old.counts.dropped;
        let items = state.item_rejects - old.counts.item_rejects;
        let bytes = state.byte_rejects - old.counts.byte_rejects;
        if state.delivered[0] != total as usize
            || state.delivered[1] == 0
            || state.delivered[1] >= total as usize
            || dropped != total as u64 - state.delivered[1] as u64
            || dropped != items + bytes
            || state.process_rejects != old.counts.process_rejects
            || state.in_flight_bytes != 0
            || (payload_bytes == 64 && (items == 0 || bytes != 0))
            || (payload_bytes == 16_384 && (bytes == 0 || items != 0))
        {
            return Err(format!(
                "subscriber saturation did not reconcile: before={:?}, after={state:?}",
                old.counts
            ));
        }
        losses += dropped;
    }
    println!(
        "EVENT_OVERLOAD {}",
        kxed::serde_json::json!({
            "n": nodes.len(), "payload_bytes": payload_bytes, "attempted": total, "accepted": total,
            "fast_callbacks": total as usize * nodes.len(), "fast_callbacks_per_second": total as f64 * nodes.len() as f64 / fast_seconds,
            "slow_callbacks": states.iter().map(|state| state.delivered[1]).collect::<Vec<_>>(), "dropped": losses,
            "scope": if payload_bytes == 64 { "subscriber_items" } else { "subscriber_bytes" }, "status": "PASS",
        })
    );
    Ok(())
}

pub async fn panic_isolation(nodes: &mut [Node]) -> Result<(), String> {
    let before = reports(nodes).await?;
    nodes[0].ok(&Command::Fault { panic: true }).await?;
    nodes[0].ok(&Command::Fault { panic: false }).await?;
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let after = reports(nodes).await?;
            let complete = before.iter().zip(&after).all(|(old, new)| {
                new.counts.panics == old.counts.panics + 1
                    && new.counts.faults == [old.counts.faults[0] + 1, old.counts.faults[1] + 2]
                    && new.counts.in_flight_bytes == 0
            });
            if complete {
                return Ok::<_, String>(());
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .map_err(|_| "Event panic isolated neither subscriber nor its next message")??;
    println!(
        "EVENT_PANIC n={} panics={} surviving_callbacks={} status=PASS",
        nodes.len(),
        nodes.len(),
        nodes.len() * 3
    );
    Ok(())
}

pub async fn restart(
    launcher: &Launcher,
    nodes: &mut Vec<Node>,
    namespace: &str,
    addresses: &[String],
    run: u64,
) -> Result<(), String> {
    let count = nodes.len();
    let mut victim = nodes.pop().ok_or("missing restart victim")?;
    let old_pid = victim.pid;
    victim.kill().await?;
    super::converge(nodes).await?;
    deliver(nodes, run, 48).await?;
    let mut replacement = Node::spawn(
        launcher,
        count - 1,
        namespace,
        count,
        &addresses[count - 1],
        &addresses[0],
    )?;
    replacement.ready(&addresses[count - 1]).await?;
    let new_pid = replacement.pid;
    nodes.push(replacement);
    super::converge(nodes).await?;
    verify(&nodes.last_mut().expect("replacement").report().await?, 0)?;
    deliver(nodes, run + 1, 48).await?;
    println!(
        "EVENT_RESTART n={count} old_pid={old_pid} new_pid={new_pid} absent_events=48 replayed=0 rejoined_events=48 status=PASS"
    );
    Ok(())
}

pub async fn drain(nodes: &mut [Node], run: u64) -> Result<(), String> {
    reset(nodes, run, 64, 64, true).await?;
    for first in (0..64).step_by(16) {
        if nodes[0]
            .publish(&Command::Emit {
                run,
                first,
                count: 16,
                payload_bytes: 64,
            })
            .await?
            != (16, 0)
        {
            return Err("shutdown workload rejected".into());
        }
        wait(nodes, (first + 16) as usize, false).await?;
    }
    let started = Instant::now();
    for result in futures_util::future::join_all(nodes.iter_mut().map(Node::stop)).await {
        verify(&result?.ok_or("worker stopped before drain")?, 64)?;
    }
    println!(
        "EVENT_DRAIN n={} callbacks={} shutdown_ms={:.3} in_flight_bytes=0 status=PASS",
        nodes.len(),
        nodes.len() * 128,
        started.elapsed().as_secs_f64() * 1000.0
    );
    Ok(())
}

pub async fn deliver(nodes: &mut [Node], run: u64, total: u32) -> Result<(), String> {
    reset(nodes, run, total, 64, false).await?;
    for first in (0..total).step_by(16) {
        let count = 16.min(total - first);
        if nodes[0]
            .publish(&Command::Emit {
                run,
                first,
                count,
                payload_bytes: 64,
            })
            .await?
            != (count, 0)
        {
            return Err("healthy behavior probe rejected".into());
        }
        wait(nodes, (first + count) as usize, true).await?;
    }
    for report in reports(nodes).await? {
        verify(&report, total as usize)?;
    }
    Ok(())
}
