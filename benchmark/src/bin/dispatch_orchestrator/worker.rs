use super::protocol::{Command, Observation, Reply};
use super::workload;
use kxed::app::AppCtxAccess as _;
use kxed::config::ConfigLoader;
use kxed::{App, AppCtx};
use kxed_runtime::fabric::FabricHandle;
use std::io::Write;
use std::sync::atomic::Ordering;
use tokio::io::{AsyncBufReadExt, BufReader};

/// 指令数测量设了它：Task 的空闲领取按墙钟走，在 valgrind 里会随窗口长短混进每次调用的 Ir。
const QUIET_ENV: &str = "KXED_BENCH_DISPATCH_QUIET_BACKGROUND";

pub async fn run() -> Result<(), String> {
    let count = required("KXED_BENCH_DISPATCH_N")?
        .parse::<usize>()
        .map_err(|_| "invalid node count")?;
    let index = required("KXED_BENCH_DISPATCH_INDEX")?
        .parse::<usize>()
        .map_err(|_| "invalid node index")?;
    let seed = required("KXED_BENCH_DISPATCH_SEED")?;
    let gossip = required("KXED_BENCH_DISPATCH_GOSSIP")?;
    let namespace = required("KXED_BENCH_DISPATCH_NAMESPACE")?;
    let executors = optional("KXED_BENCH_DISPATCH_EXECUTORS")
        .map_or(Ok(count), |value| value.parse::<usize>())
        .map_err(|_| "invalid executor count")?;
    let execute = optional("KXED_BENCH_DISPATCH_EXECUTE").is_none_or(|value| value != "false");
    let timeout = optional("KXED_BENCH_DISPATCH_TIMEOUT").unwrap_or_else(|| "5s".into());
    let ephemeral = format!("{}:0", kxed_bench::launch::bind_host()?);
    let loader = ConfigLoader::testing()
        .with_override("fabric.cluster.bind", ephemeral.as_str())
        .and_then(|loader| loader.with_override("fabric.gossip.bind", gossip))
        .and_then(|loader| loader.with_override("fabric.cluster.id", namespace))
        .and_then(|loader| loader.with_override("fabric.psk", kxed_bench::launch::FABRIC_PSK))
        .and_then(|loader| loader.with_override("fabric.node_id", format!("{:032x}", index + 1)))
        .and_then(|loader| loader.with_override("fabric.generation", 1_u64))
        .and_then(|loader| {
            loader.with_override(
                "fabric.seeds",
                if seed.is_empty() { vec![] } else { vec![seed] },
            )
        })
        .and_then(|loader| loader.with_override("fabric.placement.quorum", count / 2 + 1))
        .and_then(|loader| loader.with_override("server.public.enabled", false))
        .and_then(|loader| loader.with_override("server.http.bind", ephemeral.as_str()))
        .and_then(|loader| loader.with_override("tasks.storage.url", "sqlite::memory:"))
        .and_then(|loader| loader.with_override("tasks.execution.enabled", execute))
        .and_then(|loader| loader.with_override("dispatch.timeout", timeout))
        .map_err(|error| error.to_string())?;
    let loader = if optional(QUIET_ENV).is_some() {
        loader
            .with_override("tasks.storage.lease_duration", "3h")
            .and_then(|loader| loader.with_override("tasks.storage.poll_interval", "1h"))
            .map_err(|error| error.to_string())?
    } else {
        loader
    };
    let running = App::new()
        .config(loader)
        .start()
        .await
        .map_err(|error| error.to_string())?;
    let fabric = running
        .state::<FabricHandle>()
        .ok_or("missing FabricHandle")?;
    let app = running.app().clone();
    let result = async {
        send(&Reply::Ready {
            pid: std::process::id(),
        })?;
        serve(&fabric, &app, count, executors).await
    }
    .await;
    let shutdown = running.shutdown().await.map_err(|error| error.to_string());
    match (result, shutdown) {
        (Ok(()), Ok(())) => send(&Reply::Stopped),
        (Err(left), Err(right)) => Err(format!("{left}; shutdown: {right}")),
        (Err(error), Ok(())) | (Ok(()), Err(error)) => Err(error),
    }
}

async fn serve(
    fabric: &FabricHandle,
    app: &AppCtx,
    count: usize,
    executors: usize,
) -> Result<(), String> {
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut holding = Vec::new();
    while let Some(line) = lines.next_line().await.map_err(|error| error.to_string())? {
        let command = kxed::serde_json::from_str(&line).map_err(|error| error.to_string())?;
        let reply = match command {
            Command::Cluster => Reply::Cluster {
                ready: fabric.live_nodes().len() == count
                    && fabric.session_count() == count - 1
                    && fabric.eligible_task_load_snapshot().as_slice().len() == executors
                    && fabric
                        .live_nodes()
                        .into_iter()
                        .filter(|id| *id != fabric.local_id())
                        .all(|id| fabric.outbound_credit(id) > 0),
            },
            Command::Reset => {
                workload::COMPLETED.store(0, Ordering::Relaxed);
                Reply::Observation(observation()?)
            }
            Command::Run {
                mode,
                compute,
                first,
                count,
                window,
            } => Reply::Measured(
                workload::run(fabric, app, mode, compute, first, count, window).await?,
            ),
            Command::Report => Reply::Observation(observation()?),
            Command::Hold { count } => {
                for _ in 0..count {
                    let app = app.clone();
                    holding.push(tokio::spawn(async move { workload::held_call(&app).await }));
                }
                Reply::Holding
            }
            Command::Held => Reply::Held(workload::HELD.load(Ordering::Relaxed)),
            Command::Outcomes => {
                let mut outcomes = Vec::with_capacity(holding.len());
                for call in holding.drain(..) {
                    outcomes.push(call.await.map_err(|error| error.to_string())?);
                }
                Reply::Outcomes(outcomes)
            }
            Command::Probe => Reply::Probed(workload::probe(app).await),
            Command::Stop => return Ok(()),
        };
        send(&reply)?;
    }
    Err("dispatch controller disconnected".into())
}

fn observation() -> Result<Observation, String> {
    Ok(Observation {
        completed: workload::COMPLETED.load(Ordering::Relaxed),
        resources: kxed_bench::resources::capture()?,
    })
}

fn send(reply: &Reply) -> Result<(), String> {
    let mut stdout = std::io::stdout().lock();
    kxed::serde_json::to_writer(&mut stdout, reply).map_err(|error| error.to_string())?;
    writeln!(stdout).map_err(|error| error.to_string())?;
    stdout.flush().map_err(|error| error.to_string())
}

fn required(key: &str) -> Result<String, String> {
    std::env::var(key).map_err(|_| format!("missing {key}"))
}

fn optional(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|value| !value.is_empty())
}
