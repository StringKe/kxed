use futures_util::stream::{FuturesUnordered, StreamExt};
use kxed_bench::{percentile_us, BenchCommand, CommandResult};
use kxed_runtime::fabric::{AskError, Dest, FabricHandle};
use std::future::Future;
use std::time::{Duration, Instant};

const ASK_IN_FLIGHT: usize = 32;

enum AskOutcome {
    Ok,
    Busy,
    Error,
}

struct AskSample {
    outcome: AskOutcome,
    latency_us: u64,
}

#[derive(Default)]
struct AskRun {
    ok: u64,
    busy: u64,
    errors: u64,
    latencies: Vec<u64>,
    max_in_flight: usize,
}

impl AskRun {
    fn record(&mut self, sample: AskSample) {
        match sample.outcome {
            AskOutcome::Ok => {
                self.ok += 1;
                self.latencies.push(sample.latency_us);
            }
            AskOutcome::Busy => self.busy += 1,
            AskOutcome::Error => self.errors += 1,
        }
    }

    fn into_command(mut self, seq: u64) -> CommandResult {
        CommandResult {
            seq,
            op: "ask".into(),
            ok: self.ok,
            busy: self.busy,
            errors: self.errors,
            p50_us: percentile_us(&mut self.latencies, 0.50),
            p99_us: percentile_us(&mut self.latencies, 0.99),
            ..CommandResult::default()
        }
    }
}

pub(super) async fn run_ask(fabric: FabricHandle, command: BenchCommand) -> CommandResult {
    let peer = fabric
        .live_nodes()
        .into_iter()
        .find(|node| *node != fabric.local_id());
    let Some(peer) = peer else {
        return CommandResult {
            seq: command.seq,
            op: "ask".into(),
            errors: 1,
            ..CommandResult::default()
        };
    };
    let launch_deadline = Instant::now() + Duration::from_millis(command.duration_ms);
    drive_bounded(
        ASK_IN_FLIGHT,
        || Instant::now() < launch_deadline,
        || {
            let handle = fabric.clone();
            async move { ask_once(handle, peer).await }
        },
    )
    .await
    .into_command(command.seq)
}

async fn ask_once(fabric: FabricHandle, peer: kxed_runtime::fabric::NodeId) -> AskSample {
    let started = Instant::now();
    let result = fabric
        .ask(
            Dest::Node(peer),
            40,
            bytes::Bytes::from_static(b"mesh-ask"),
            Duration::from_millis(500),
        )
        .await;
    let outcome = match result {
        Ok(_) => AskOutcome::Ok,
        Err(AskError::Busy | AskError::Overloaded) => AskOutcome::Busy,
        Err(_) => AskOutcome::Error,
    };
    AskSample {
        outcome,
        latency_us: started.elapsed().as_micros() as u64,
    }
}

async fn drive_bounded<F, Fut, W>(limit: usize, mut within_window: W, mut launch: F) -> AskRun
where
    F: FnMut() -> Fut,
    Fut: Future<Output = AskSample>,
    W: FnMut() -> bool,
{
    assert!(limit > 0, "ask concurrency must be positive");
    let mut tasks = FuturesUnordered::<Fut>::new();
    let mut run = AskRun::default();
    loop {
        while tasks.len() < limit && within_window() {
            tasks.push(launch());
            run.max_in_flight = run.max_in_flight.max(tasks.len());
        }
        let Some(sample) = tasks.next().await else {
            return run;
        };
        run.record(sample);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tokio::sync::Semaphore;

    #[tokio::test]
    async fn bounded_driver_caps_in_flight_and_aggregates_results() {
        const TOTAL: usize = 70;
        let launched = Arc::new(AtomicUsize::new(0));
        let active = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let gate = Arc::new(Semaphore::new(0));
        let release_active = active.clone();
        let release_gate = gate.clone();
        let release = tokio::spawn(async move {
            while release_active.load(Ordering::SeqCst) < ASK_IN_FLIGHT {
                tokio::task::yield_now().await;
            }
            release_gate.add_permits(TOTAL);
        });

        let within_launched = launched.clone();
        let launch_count = launched.clone();
        let launch_active = active.clone();
        let launch_peak = peak.clone();
        let launch_gate = gate.clone();
        let run = drive_bounded(
            ASK_IN_FLIGHT,
            move || within_launched.load(Ordering::SeqCst) < TOTAL,
            move || {
                let index = launch_count.fetch_add(1, Ordering::SeqCst);
                let active = launch_active.clone();
                let peak = launch_peak.clone();
                let gate = launch_gate.clone();
                async move {
                    let current = active.fetch_add(1, Ordering::SeqCst) + 1;
                    peak.fetch_max(current, Ordering::SeqCst);
                    let _permit = gate.acquire().await.unwrap();
                    active.fetch_sub(1, Ordering::SeqCst);
                    AskSample {
                        outcome: match index % 3 {
                            0 => AskOutcome::Ok,
                            1 => AskOutcome::Busy,
                            _ => AskOutcome::Error,
                        },
                        latency_us: index as u64 + 1,
                    }
                }
            },
        )
        .await;
        release.await.unwrap();

        assert_eq!(run.max_in_flight, ASK_IN_FLIGHT);
        assert_eq!(peak.load(Ordering::SeqCst), ASK_IN_FLIGHT);
        assert_eq!(active.load(Ordering::SeqCst), 0);
        let result = run.into_command(7);
        assert_eq!((result.ok, result.busy, result.errors), (24, 23, 23));
        assert_eq!((result.p50_us, result.p99_us), (34, 70));
    }
}
