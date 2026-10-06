use super::sustained::run::WindowSample;
use super::sustained::{self, Sustained, Window};
use super::{resources, workload};
use kxed::prelude::{Deserialize, Serialize};
use kxed::{App, ConfigLoader, RuntimeConfig, TaskService};
use kxed_fabric::FabricHandle;
use std::io::Write;
use tokio::io::{AsyncBufReadExt, BufReader};

pub const WARMUP: u64 = 32;

#[derive(Debug, Serialize, Deserialize)]
pub enum Reply {
    Ready {
        pid: u32,
        seed: String,
        storage_poll_interval_millis: u64,
        scheduling_enabled: bool,
    },
    Cluster {
        live: usize,
        sessions: usize,
    },
    Sample(resources::Sample),
    Measured(workload::Measurement),
    Scheduled,
    CpuWindow {
        before: WindowSample,
        after: WindowSample,
    },
    Sustained(Sustained),
    Stopped,
}

pub async fn run() -> Result<(), String> {
    kxed_bench::init_app_logging();
    let url = required("KXED_TASK_BENCH_DATABASE_URL")?;
    let poll_interval_millis = poll_interval_millis()?;
    emit_mode()?;
    let scheduling_enabled: bool = required("KXED_TASK_BENCH_SCHEDULING")?
        .parse()
        .map_err(|_| "invalid scheduling flag")?;
    let namespace = required("KXED_TASK_BENCH_NAMESPACE")?;
    let gossip = required("KXED_TASK_BENCH_GOSSIP")?;
    let nodes: usize = required("KXED_TASK_BENCH_N")?
        .parse()
        .map_err(|_| "invalid worker count")?;
    let seed = std::env::var("KXED_TASK_BENCH_SEED").unwrap_or_default();
    let ephemeral = format!("{}:0", kxed_bench::launch::bind_host()?);
    let repository = ConfigLoader::testing()
        .with_override("fabric.cluster.bind", ephemeral.as_str())
        .and_then(|loader| loader.with_override("fabric.gossip.bind", gossip))
        .and_then(|loader| loader.with_override("fabric.cluster_id", &namespace))
        .and_then(|loader| loader.with_override("fabric.psk", kxed_bench::launch::FABRIC_PSK))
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
        .and_then(|loader| loader.with_override("tasks.concurrency", 8))
        .and_then(|loader| loader.with_override("tasks.scheduling.enabled", scheduling_enabled))
        .and_then(|loader| loader.with_override("tasks.map.per_root_in_flight", 8))
        .and_then(|loader| loader.with_override("tasks.storage.url", url))
        .and_then(|loader| loader.with_override("tasks.storage.namespace", namespace))
        .and_then(|loader| {
            loader.with_override(
                "tasks.storage.poll_interval",
                format!("{poll_interval_millis}ms"),
            )
        })
        .and_then(ConfigLoader::load)
        .map_err(|error| error.to_string())?;
    let running = App::new()
        .runtime_config(
            RuntimeConfig::from_repository(repository).map_err(|error| error.to_string())?,
        )
        .start()
        .await
        .map_err(|error| error.to_string())?;
    let service = running
        .state::<TaskService>()
        .ok_or("App omitted TaskService")?;
    let fabric = running
        .state::<FabricHandle>()
        .ok_or("App omitted FabricHandle")?;
    let seed = fabric
        .gossip_advertise()
        .ok_or("App omitted gossip address")?
        .to_string();
    let result = async {
        send(&Reply::Ready {
            pid: std::process::id(),
            seed,
            storage_poll_interval_millis: service.settings().storage_poll_interval().as_millis()
                as u64,
            scheduling_enabled: service.settings().scheduling_enabled,
        })?;
        serve(&service, &fabric).await
    }
    .await;
    let shutdown = running
        .shutdown()
        .await
        .map_err(|error| format!("App shutdown: {error}"));
    match (result, shutdown) {
        (Ok(()), Ok(())) => send(&Reply::Stopped),
        (Err(left), Err(right)) => Err(format!("{left}; {right}")),
        (Err(error), Ok(())) | (Ok(()), Err(error)) => Err(error),
    }
}

async fn serve(service: &TaskService, fabric: &FabricHandle) -> Result<(), String> {
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut cpu_window = None;
    while let Some(command) = lines.next_line().await.map_err(|error| error.to_string())? {
        let fields: Vec<&str> = command.split_whitespace().collect();
        let reply = match fields.as_slice() {
            ["cluster"] => Reply::Cluster {
                live: fabric.live_nodes().len(),
                sessions: fabric.session_count(),
            },
            ["sample"] => Reply::Sample(resources::settled(service).await?),
            ["warmup"] => Reply::Measured(workload::normal(service, WARMUP).await?),
            ["normal"] => Reply::Measured(workload::normal(service, workload::PARTITIONS).await?),
            ["map_reduce"] => Reply::Measured(workload::graph(service).await?),
            ["cpu_window", open, close] => {
                let parse = |value: &str| value.parse().map_err(|_| "invalid CPU window");
                cpu_window = Some(sustained::run::cpu_window(
                    service.clone(),
                    parse(open)?,
                    parse(close)?,
                ));
                Reply::Scheduled
            }
            ["cpu_window_result"] => {
                let (before, after) = cpu_window
                    .take()
                    .ok_or("CPU window was not scheduled")?
                    .await
                    .map_err(|error| error.to_string())??;
                Reply::CpuWindow { before, after }
            }
            ["normal_sustained", window @ ..] => {
                Reply::Sustained(sustained::run::normal(service, Window::decode(window)?).await?)
            }
            ["map_reduce_sustained", window @ ..] => Reply::Sustained(
                sustained::run::map_reduce(service, Window::decode(window)?).await?,
            ),
            ["stop"] => return Ok(()),
            _ => return Err("unknown Task benchmark command".into()),
        };
        send(&reply)?;
    }
    Err("Task benchmark controller disconnected".into())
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

pub fn poll_interval_millis() -> Result<u64, String> {
    match std::env::var("KXED_TASK_BENCH_POLL_INTERVAL_MS") {
        Ok(value) => value
            .parse::<u64>()
            .ok()
            .filter(|value| (1..=1000).contains(value))
            .ok_or("KXED_TASK_BENCH_POLL_INTERVAL_MS must be 1..=1000".into()),
        Err(std::env::VarError::NotPresent) => Ok(100),
        Err(_) => Err("invalid KXED_TASK_BENCH_POLL_INTERVAL_MS".into()),
    }
}

/// Map 的 child 接纳方式：默认 `batch` 调用 `emit_all`，`each` 逐个 `emit`，只用于对照批量接纳的收益。
pub fn emit_mode() -> Result<&'static str, String> {
    match std::env::var("KXED_TASK_BENCH_EMIT").as_deref() {
        Ok("batch") | Err(std::env::VarError::NotPresent) => Ok("batch"),
        Ok("each") => Ok("each"),
        _ => Err("KXED_TASK_BENCH_EMIT must be batch or each".into()),
    }
}

pub fn emits_each() -> bool {
    static EACH: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *EACH.get_or_init(|| emit_mode() == Ok("each"))
}
