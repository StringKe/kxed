mod ask;
mod user;

use ask::run_ask;
use bytes::Bytes;
use kxed_bench::{
    epoch_ms, read_control_file, wait_until_epoch, BenchCommand, CommandResult, NodeStatus,
};
use kxed_runtime::fabric::{CountingHandler, Dest, FabricHandle, FabricSettings, Reject};
use kxed_runtime::presence::PresenceRuntime;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::task::JoinHandle;
use user::{HandlerSlot, UserHarness};

#[tokio::main(flavor = "multi_thread", worker_threads = 1)]
async fn main() {
    kxed_bench::require_release_build();
    kxed_bench::init_app_logging();
    if let Err(error) = run().await {
        eprintln!("kxed-fabric-node: {error}");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), String> {
    let config = FabricSettings::from_env().map_err(|error| error.to_string())?;
    let handler = CountingHandler::new();
    let handler_slot = HandlerSlot::new(handler.clone());
    let fabric = FabricHandle::boot(config, handler_slot.clone())
        .await
        .map_err(|error| error.to_string())?;
    let presence = PresenceRuntime::new(fabric.clone()).map_err(|error| error.to_string())?;
    let user = UserHarness::new();
    user.install(presence.clone(), handler.clone(), &handler_slot);
    let fabric_addr = fabric
        .cluster_advertise()
        .ok_or_else(|| "bench node started without Fabric TCP".to_string())?;
    let gossip_addr = fabric
        .gossip_advertise()
        .ok_or_else(|| "bench node started without gossip UDP".to_string())?;
    println!("GOSSIP {gossip_addr}");
    println!("FABRIC {fabric_addr}");
    println!("NODE {}", fabric.local_id());

    let announce_path = required_path("KXED_BENCH_FABRIC_ANNOUNCE")?;
    let status_path = required_path("KXED_BENCH_FABRIC_STATUS")?;
    let command_path = required_path("KXED_BENCH_FABRIC_COMMAND")?;
    atomic_write(
        &announce_path,
        &format!(
            "{} {} {} {}\n",
            fabric.local_id(),
            gossip_addr,
            fabric_addr,
            std::process::id()
        ),
    )?;

    let mut interval = tokio::time::interval(Duration::from_millis(20));
    let mut last_seq = 0u64;
    let mut result = CommandResult {
        op: "idle".into(),
        ..CommandResult::default()
    };
    let mut active: Option<JoinHandle<CommandResult>> = None;

    loop {
        tokio::select! {
            _ = interval.tick() => {}
            signal = tokio::signal::ctrl_c() => {
                if signal.is_ok() {
                    presence.shutdown().await.map_err(|error| error.to_string())?;
                    fabric.shutdown().await;
                    return Ok(());
                }
            }
        }

        if active
            .as_ref()
            .map(JoinHandle::is_finished)
            .unwrap_or(false)
        {
            result = match active.take().expect("active command").await {
                Ok(result) => result,
                Err(_) => CommandResult {
                    seq: last_seq,
                    op: "failed".into(),
                    errors: 1,
                    ..CommandResult::default()
                },
            };
        }

        let status = build_status(&fabric, &handler, &user, result.clone());
        atomic_write(&status_path, &status.encode())?;

        if active.is_some() {
            continue;
        }
        let Some(command) = read_command(&command_path) else {
            continue;
        };
        if command.seq <= last_seq {
            continue;
        }
        last_seq = command.seq;
        if command.op == "stop" {
            result = CommandResult {
                seq: command.seq,
                op: "stop".into(),
                ..CommandResult::default()
            };
            let status = build_status(&fabric, &handler, &user, result);
            atomic_write(&status_path, &status.encode())?;
            presence
                .shutdown()
                .await
                .map_err(|error| error.to_string())?;
            fabric.shutdown().await;
            return Ok(());
        }
        result = CommandResult {
            seq: command.seq,
            op: "running".into(),
            ..CommandResult::default()
        };
        let command_fabric = fabric.clone();
        let command_presence = presence.clone();
        let command_user = user.clone();
        active = Some(tokio::spawn(async move {
            execute_command(command_fabric, command_presence, command_user, command).await
        }));
    }
}

fn build_status(
    fabric: &FabricHandle,
    handler: &CountingHandler,
    user: &UserHarness,
    result: CommandResult,
) -> NodeStatus {
    NodeStatus {
        node: fabric.local_id().hex(),
        heartbeat_ms: epoch_ms(),
        sessions: fabric.session_count(),
        live: fabric.live_nodes().len(),
        received: handler.tells.load(Ordering::Relaxed),
        user_received: user.received(),
        user_routes: user.route_count(fabric),
        result,
    }
}

async fn execute_command(
    fabric: FabricHandle,
    presence: Arc<PresenceRuntime>,
    user: Arc<UserHarness>,
    command: BenchCommand,
) -> CommandResult {
    wait_until_epoch(command.start_ms).await;
    match command.op.as_str() {
        "tell" => run_tell(fabric, command).await,
        "ask" => run_ask(fabric, command).await,
        "bind-user" => user.bind(&presence, command.seq),
        "tell-user" => user.tell(&presence, command.seq).await,
        _ => CommandResult {
            seq: command.seq,
            op: "unknown".into(),
            errors: 1,
            ..CommandResult::default()
        },
    }
}

async fn run_tell(fabric: FabricHandle, command: BenchCommand) -> CommandResult {
    let peers: Vec<_> = fabric
        .live_nodes()
        .into_iter()
        .filter(|node| *node != fabric.local_id())
        .collect();
    let mut result = CommandResult {
        seq: command.seq,
        op: "tell".into(),
        ..CommandResult::default()
    };
    if peers.is_empty() {
        result.errors = 1;
        return result;
    }
    let started = Instant::now();
    let duration = Duration::from_millis(command.duration_ms);
    let mut cursor = 0usize;
    while started.elapsed() < duration {
        let peer = peers[cursor % peers.len()];
        cursor = cursor.wrapping_add(1);
        let call_started = Instant::now();
        match fabric.tell(Dest::Node(peer), 40, Bytes::from_static(&[0u8; 64])) {
            Ok(()) => result.ok += 1,
            Err(Reject::Busy) => {
                result.busy += 1;
                result.max_busy_us = result
                    .max_busy_us
                    .max(call_started.elapsed().as_micros() as u64);
            }
            Err(_) => result.errors += 1,
        }
        if cursor.is_multiple_of(32) {
            tokio::task::yield_now().await;
        }
    }
    result
}

fn required_path(name: &str) -> Result<PathBuf, String> {
    std::env::var_os(name)
        .map(PathBuf::from)
        .ok_or_else(|| format!("missing {name}"))
}

fn read_command(path: &Path) -> Option<BenchCommand> {
    BenchCommand::decode(&read_control_file(path)?)
}

fn atomic_write(path: &Path, contents: &str) -> Result<(), String> {
    let temp = sibling_temp(path);
    std::fs::write(&temp, contents).map_err(|error| error.to_string())?;
    std::fs::rename(&temp, path).map_err(|error| error.to_string())
}

fn sibling_temp(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy())
        .unwrap_or_default();
    path.with_file_name(format!("{name}.tmp"))
}
