use super::compute::Compute;
use super::observation::{self, Convergence, Counts, Fault, Probe, Report};
use kxed::prelude::*;
use kxed::serde::{Deserialize, Serialize};
use kxed::{ConfigLoader, EventService, RuntimeConfig};
use kxed_fabric::FabricHandle;
use std::io::Write;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};

#[derive(Debug, Serialize, Deserialize)]
#[serde(crate = "kxed::serde")]
pub enum Command {
    Cluster,
    Probe,
    Reset {
        run: u64,
        total: u32,
        payload_bytes: usize,
        block_second: bool,
    },
    ResetCompute {
        run: u64,
        expected: Vec<u64>,
    },
    EmitCompute {
        run: u64,
        first: u32,
        count: u32,
    },
    Emit {
        run: u64,
        first: u32,
        count: u32,
        payload_bytes: usize,
    },
    Wait {
        first: usize,
        second: usize,
        settled: bool,
    },
    Snapshot,
    Report,
    Release,
    Fault {
        panic: bool,
    },
    Stop,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(crate = "kxed::serde")]
pub enum Reply {
    Ready {
        pid: u32,
        gossip: String,
    },
    Cluster {
        live: usize,
        sessions: usize,
        ready_senders: Vec<u32>,
    },
    Ok,
    Published {
        accepted: u32,
        rejected: u32,
    },
    State(Counts),
    Report(Report),
    Stopped(Report),
}

pub async fn run() -> Result<(), String> {
    let gossip = required("KXED_EVENT_BENCH_GOSSIP")?;
    let namespace = required("KXED_EVENT_BENCH_NAMESPACE")?;
    let seed = required("KXED_EVENT_BENCH_SEED")?;
    let nodes: usize = required("KXED_EVENT_BENCH_N")?
        .parse()
        .map_err(|_| "invalid node count")?;
    let ephemeral = format!("{}:0", kxed_bench::launch::bind_host()?);
    let repository = ConfigLoader::testing()
        .with_override("fabric.cluster.bind", ephemeral.as_str())
        .and_then(|loader| loader.with_override("fabric.gossip.bind", gossip))
        .and_then(|loader| loader.with_override("fabric.cluster_id", namespace))
        .and_then(|loader| {
            loader.with_override(
                "fabric.seeds",
                if seed.is_empty() { vec![] } else { vec![seed] },
            )
        })
        .and_then(|loader| loader.with_override("fabric.placement.quorum", nodes / 2 + 1))
        .and_then(|loader| loader.with_override("server.public.enabled", false))
        .and_then(|loader| loader.with_override("server.http.bind", ephemeral.as_str()))
        .and_then(|loader| loader.with_override("server.tcp.bind", ephemeral.as_str()))
        .and_then(|loader| loader.with_override("server.udp.bind", ephemeral.as_str()))
        .and_then(|loader| loader.with_override("tasks.storage.url", "sqlite::memory:"))
        .and_then(ConfigLoader::load)
        .map_err(|error| error.to_string())?;
    let running = App::new()
        .runtime_config(
            RuntimeConfig::from_repository(repository).map_err(|error| error.to_string())?,
        )
        .events(|events| {
            events.register::<Probe>();
            events.register::<Compute>();
            events.register::<Fault>();
            events.register::<Convergence>();
        })
        .start()
        .await
        .map_err(|error| error.to_string())?;
    let service = running
        .state::<EventService>()
        .ok_or("App omitted EventService")?;
    let fabric = running
        .state::<FabricHandle>()
        .ok_or("App omitted FabricHandle")?;
    let result = async {
        send(&Reply::Ready {
            pid: std::process::id(),
            gossip: fabric
                .gossip_advertise()
                .ok_or("missing gossip address")?
                .to_string(),
        })?;
        serve(&service, &fabric).await
    }
    .await;
    observation::release();
    let shutdown = running.shutdown().await.map_err(|error| error.to_string());
    match (result, shutdown) {
        (Ok(()), Ok(())) => send(&Reply::Stopped(observation::report(&service)?)),
        (Err(left), Err(right)) => Err(format!("{left}; shutdown: {right}")),
        (Err(error), Ok(())) | (Ok(()), Err(error)) => Err(error),
    }
}

async fn serve(service: &Arc<EventService>, fabric: &FabricHandle) -> Result<(), String> {
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    while let Some(line) = lines.next_line().await.map_err(|error| error.to_string())? {
        let command = kxed::serde_json::from_str(&line).map_err(|error| error.to_string())?;
        let reply = match command {
            Command::Cluster => Reply::Cluster {
                live: fabric.live_nodes().len(),
                sessions: fabric.session_count(),
                ready_senders: observation::ready_senders(),
            },
            Command::Probe => match (Convergence {
                publisher: std::process::id(),
            })
            .emit()
            {
                Ok(()) => Reply::Published {
                    accepted: 1,
                    rejected: 0,
                },
                Err(Reject::Busy | Reject::NoRoute | Reject::PeerDead) => Reply::Published {
                    accepted: 0,
                    rejected: 1,
                },
                Err(error) => return Err(format!("Event convergence probe: {error:?}")),
            },
            Command::Reset {
                run,
                total,
                payload_bytes,
                block_second,
            } => {
                if total > 65_536 || payload_bytes > 16_384 {
                    return Err("invalid benchmark reset".into());
                }
                settle(service, 0, 0, true).await?;
                observation::reset(run, total, payload_bytes, block_second);
                Reply::Ok
            }
            Command::ResetCompute { run, expected } => {
                if expected.is_empty() || expected.len() > super::compute::EVENTS as usize {
                    return Err("invalid computation reset".into());
                }
                settle(service, 0, 0, true).await?;
                observation::reset_compute(run, expected);
                Reply::Ok
            }
            Command::EmitCompute { run, first, count } => {
                let end = first.checked_add(count).ok_or("sequence overflow")?;
                if count > 32 || end > super::compute::EVENTS {
                    return Err("invalid computation publish command".into());
                }
                let mut accepted = 0;
                let mut rejected = 0;
                for sequence in first..end {
                    match (Compute {
                        run,
                        sequence,
                        sent_micros: observation::now_micros(),
                    })
                    .emit()
                    {
                        Ok(()) => accepted += 1,
                        Err(Reject::Busy | Reject::NoRoute) => rejected += 1,
                        Err(error) => return Err(format!("Event compute publish: {error:?}")),
                    }
                }
                Reply::Published { accepted, rejected }
            }
            Command::Emit {
                run,
                first,
                count,
                payload_bytes,
            } => {
                if count > 1024 || payload_bytes > 16_384 {
                    return Err("invalid benchmark publish command".into());
                }
                let mut accepted = 0;
                let mut rejected = 0;
                for sequence in first..first.checked_add(count).ok_or("sequence overflow")? {
                    let event = Probe {
                        run,
                        sequence,
                        sent_micros: observation::now_micros(),
                        payload: vec![sequence as u8; payload_bytes],
                    };
                    match event.emit() {
                        Ok(()) => accepted += 1,
                        Err(Reject::Busy | Reject::NoRoute) => rejected += 1,
                        Err(error) => return Err(format!("Event publish: {error:?}")),
                    }
                }
                Reply::Published { accepted, rejected }
            }
            Command::Wait {
                first,
                second,
                settled,
            } => Reply::State(settle(service, first, second, settled).await?),
            Command::Snapshot => Reply::State(observation::counts(service)),
            Command::Report => Reply::Report(observation::report(service)?),
            Command::Release => {
                observation::release();
                Reply::Ok
            }
            Command::Fault { panic } => {
                Fault { panic }
                    .emit()
                    .map_err(|error| format!("fault publish: {error:?}"))?;
                Reply::Ok
            }
            Command::Stop => return Ok(()),
        };
        send(&reply)?;
    }
    Err("Event benchmark controller disconnected".into())
}

/// 等待在 Event 回调所在的 worker 上协作让出；留在主线程时，唤醒与自旋都在唯一 vCPU 上与 worker 争抢。
async fn settle(
    service: &Arc<EventService>,
    first: usize,
    second: usize,
    settled: bool,
) -> Result<Counts, String> {
    let service = Arc::clone(service);
    tokio::spawn(async move { wait(&service, first, second, settled).await })
        .await
        .map_err(|error| error.to_string())?
}

async fn wait(
    service: &EventService,
    first: usize,
    second: usize,
    settled: bool,
) -> Result<Counts, String> {
    observation::wake_at(first, second);
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let changed = observation::CHANGED.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            let counts = observation::counts(service);
            if counts.invalid != 0 || counts.duplicates != 0 {
                return Err(format!("invalid or duplicated Event delivery: {counts:?}"));
            }
            if counts.delivered[0] >= first
                && counts.delivered[1] >= second
                && (!settled || counts.inflight_bytes == 0)
            {
                return Ok(counts);
            }
            if counts.delivered[0] >= first && counts.delivered[1] >= second {
                tokio::task::yield_now().await;
            } else {
                changed.await;
            }
        }
    })
    .await
    .map_err(|_| {
        format!(
            "Event delivery timeout: expected=[{first},{second}], actual={:?}",
            observation::counts(service)
        )
    })?
}

fn send(reply: &Reply) -> Result<(), String> {
    let mut stdout = std::io::stdout().lock();
    kxed::serde_json::to_writer(&mut stdout, reply).map_err(|error| error.to_string())?;
    writeln!(stdout).map_err(|error| error.to_string())?;
    stdout.flush().map_err(|error| error.to_string())
}

fn required(name: &str) -> Result<String, String> {
    std::env::var(name).map_err(|_| format!("{name} is required"))
}
