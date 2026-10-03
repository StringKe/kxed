// 调整 RLIMIT_NOFILE 只有 libc FFI，std 没有安全封装。
#![allow(unsafe_code)]

use crate::run::{saturate, LoadFuture, Outcome, Overflow, Plan, Report};
use bytes::Bytes;
use kxed_fabric::{
    tcp_pair, AckErr, AskHandlerError, CountingHandler, DegradedReason, Dest, EchoHandler,
    Envelope, FabricConfig, FabricDetector, FabricHandle, MailboxHandler, NodeId, Reject,
    INITIAL_CREDIT, MAX_NODES, MAX_PAYLOAD, PROBE_CREDIT_RESERVE,
};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const KIND: u16 = 40;

fn ack_outcome(result: Result<(), AckErr>) -> Result<Outcome, String> {
    match result {
        Ok(()) => Ok(Outcome::Accepted),
        Err(AckErr::Busy | AckErr::Overloaded) => Ok(Outcome::Rejected),
        Err(other) => Err(format!("tell_acked: {other:?}")),
    }
}

async fn settle_credit(sender: &FabricHandle, peer: NodeId) {
    while sender.outbound_credit(peer) != INITIAL_CREDIT {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

fn full_payload() -> Bytes {
    Bytes::from(vec![7u8; MAX_PAYLOAD])
}

/// 每 50ms 暂停接收端 consumer 40ms：暂停期间 64KiB 帧排到约 127 条就撞上 8MiB 入站字节预算，其余 `Busy`；
/// 恢复的 10ms 内积压排空。任务总以恢复收尾，probe 等它结束后才判定。
async fn stall_consumer(receiver: FabricHandle, stop: Arc<AtomicBool>) {
    while !stop.load(Ordering::Relaxed) {
        receiver.pause_all_peers(true);
        tokio::time::sleep(Duration::from_millis(40)).await;
        receiver.pause_all_peers(false);
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// 发送端在途不超过 32 条满载帧：信用（255）与出站字节预算（8MiB）都到不了，`Busy` 只能来自接收端入站预算。
pub(super) async fn session_inbound(window: Duration) -> Result<Report, String> {
    let (sender, receiver) = tcp_pair(CountingHandler::new(), CountingHandler::new())
        .await
        .map_err(|error| error.to_string())?;
    let peer = receiver.local_id();
    let stop = Arc::new(AtomicBool::new(false));
    let stall = tokio::spawn(stall_consumer(receiver.clone(), stop.clone()));
    let stall_abort = stall.abort_handle();
    let payload = full_payload();
    let load = {
        let sender = sender.clone();
        move || -> LoadFuture {
            let (sender, payload) = (sender.clone(), payload.clone());
            Box::pin(async move {
                ack_outcome(
                    sender
                        .tell_acked(Dest::Node(peer), KIND, payload, Duration::from_secs(5))
                        .await,
                )
            })
        }
    };
    let probe = {
        let (sender, receiver) = (sender.clone(), receiver.clone());
        async move {
            stop.store(true, Ordering::Relaxed);
            stall.await.map_err(|error| error.to_string())?;
            receiver.pause_all_peers(false);
            settle_credit(&sender, peer).await;
            sender
                .tell_acked(
                    Dest::Node(peer),
                    KIND,
                    full_payload(),
                    Duration::from_secs(5),
                )
                .await
                .map_err(|error| format!("{error:?}"))
        }
    };
    let plan = Plan {
        concurrency: 32,
        p99_limit: Duration::from_millis(50),
        overflow: Overflow::Rejects,
    };
    let report = saturate(window, plan, load, probe).await;
    stall_abort.abort();
    sender.shutdown().await;
    receiver.shutdown().await;
    report
}

/// reader 直接执行 tell，每条自旋 1ms 后才读下一帧：TCP 窗口很快塞满、发送端 writer 停住，
/// 满载帧在出站队列约 128 条时撞上 8MiB 字节预算，这时 255 条信用还没用完。
struct SlowReader;

impl MailboxHandler for SlowReader {
    fn on_tell(&self, _env: Envelope) {
        let started = Instant::now();
        while started.elapsed() < Duration::from_millis(1) {
            std::hint::spin_loop();
        }
    }

    fn on_ask(
        &self,
        env: Envelope,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
        Box::pin(async move { Ok(env.payload) })
    }
}

/// 出站字节预算与信用耗尽都返回 `Busy`；拒绝时信用仍高于探针预留就只能是字节预算，probe 要求至少见过一次。
pub(super) async fn session_outbound(window: Duration) -> Result<Report, String> {
    let (sender, receiver) = tcp_pair(CountingHandler::new(), Arc::new(SlowReader))
        .await
        .map_err(|error| error.to_string())?;
    let peer = receiver.local_id();
    let budget_rejects = Arc::new(AtomicU64::new(0));
    let payload = full_payload();
    let load = {
        let (sender, budget_rejects) = (sender.clone(), budget_rejects.clone());
        move || -> LoadFuture {
            let outcome = match sender.tell(Dest::Node(peer), KIND, payload.clone()) {
                Ok(()) => Ok(Outcome::Accepted),
                Err(Reject::Busy) => {
                    if sender.outbound_credit(peer) > PROBE_CREDIT_RESERVE {
                        budget_rejects.fetch_add(1, Ordering::Relaxed);
                    }
                    Ok(Outcome::Rejected)
                }
                Err(other) => Err(format!("tell: {other:?}")),
            };
            Box::pin(async move {
                if matches!(outcome, Ok(Outcome::Rejected)) {
                    tokio::task::yield_now().await;
                }
                outcome
            })
        }
    };
    let probe = {
        let sender = sender.clone();
        async move {
            if budget_rejects.load(Ordering::Relaxed) == 0 {
                return Err(String::from("every Busy came from exhausted credit; the 8MiB outbound byte budget never bound"));
            }
            settle_credit(&sender, peer).await;
            sender
                .tell(Dest::Node(peer), KIND, full_payload())
                .map_err(|error| format!("{error:?}"))
        }
    };
    let plan = Plan {
        concurrency: 16,
        p99_limit: Duration::from_millis(50),
        overflow: Overflow::Rejects,
    };
    let report = saturate(window, plan, load, probe).await;
    sender.shutdown().await;
    receiver.shutdown().await;
    report
}

const OVER_LIMIT: usize = 4;
const CLUSTER: usize = MAX_NODES + OVER_LIMIT;
const QUORUM: u16 = (CLUSTER / 2 + 1) as u16;
const FD_TARGET: libc::rlim_t = 10_240;
const FD_REQUIRED: libc::rlim_t = 2_048;
const CONVERGE: Duration = Duration::from_secs(60);

/// 36 个进程内节点的 listener、gossip socket 与数百条 mesh 连接两端超过 macOS 默认的 256 个描述符。
fn raise_fd_limit() -> Result<(), String> {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // 两个调用只读写 limit 这个结构体。
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) } != 0 {
        return Err(format!("getrlimit: {}", std::io::Error::last_os_error()));
    }
    let wanted = limit.rlim_max.min(FD_TARGET);
    if wanted < FD_REQUIRED {
        return Err(format!(
            "RLIMIT_NOFILE hard limit {} is below {FD_REQUIRED}",
            limit.rlim_max
        ));
    }
    if limit.rlim_cur < wanted {
        limit.rlim_cur = wanted;
        if unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limit) } != 0 {
            return Err(format!("setrlimit: {}", std::io::Error::last_os_error()));
        }
    }
    Ok(())
}

/// gossip 间隔取 100ms：撤掉的节点要在 probe 的 10s 内被 phi 判死，默认 500ms 做不到。
async fn boot_cluster() -> Result<Vec<FabricHandle>, String> {
    let mut nodes: Vec<FabricHandle> = Vec::with_capacity(CLUSTER);
    for _ in 0..CLUSTER {
        let booted = async {
            let mut config =
                FabricConfig::with_ephemeral_ports().map_err(|error| error.to_string())?;
            config.placement_quorum = QUORUM;
            config.detector = FabricDetector {
                gossip_interval: Duration::from_millis(100),
                ..FabricDetector::default()
            };
            if let Some(seed) = nodes.first().and_then(FabricHandle::gossip_advertise) {
                config.seeds = vec![seed.to_string()];
            }
            FabricHandle::boot(config, Arc::new(EchoHandler))
                .await
                .map_err(|error| error.to_string())
        }
        .await;
        match booted {
            Ok(node) => nodes.push(node),
            Err(error) => {
                shutdown_all(&nodes).await;
                return Err(error);
            }
        }
    }
    nodes.sort_by_key(FabricHandle::local_id);
    Ok(nodes)
}

async fn shutdown_all(nodes: &[FabricHandle]) {
    for node in nodes {
        node.shutdown().await;
    }
}

/// 等 observer 看见全部成员并进入超限，再找一个已有 mesh session 的保留成员作 ask 目标。
async fn converge(observer: &FabricHandle, kept: &[FabricHandle]) -> Result<NodeId, String> {
    let deadline = Instant::now() + CONVERGE;
    while Instant::now() < deadline {
        if observer.chitchat_live() == CLUSTER as u64 && !observer.within_node_limit() {
            for target in kept.iter().map(FabricHandle::local_id) {
                let reply = observer
                    .ask(
                        Dest::Node(target),
                        KIND,
                        kxed_bench::small(),
                        Duration::from_secs(1),
                    )
                    .await;
                if reply.is_ok() {
                    return Ok(target);
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Err(format!(
        "cluster of {CLUSTER} did not converge over the member limit within {CONVERGE:?}: live={}",
        observer.chitchat_live()
    ))
}

/// 超限只让放置面 fail-closed，连接面继续接客：放置判定必须是 `OverLimit`，同时 ask 照常往返。
fn placement_outcome(observer: &FabricHandle) -> Result<Outcome, String> {
    match observer.resident_hosts().degraded_reason() {
        Some(DegradedReason::OverLimit) if observer.is_accepting() => Ok(Outcome::Rejected),
        Some(DegradedReason::OverLimit) => Err("over-limit membership closed admission".into()),
        other => Err(format!(
            "placement over the member limit was {other:?} with live={}",
            observer.chitchat_live()
        )),
    }
}

/// NodeId 最大的 4 个节点是超出部分，probe 撤掉它们后成员回到 32，放置面必须离开 `OverLimit`。
pub(super) async fn members(window: Duration) -> Result<Report, String> {
    raise_fd_limit()?;
    let nodes = boot_cluster().await?;
    let observer = nodes[0].clone();
    let (kept, extras) = nodes[1..].split_at(MAX_NODES - 1);
    let target = match converge(&observer, kept).await {
        Ok(target) => target,
        Err(error) => {
            shutdown_all(&nodes).await;
            return Err(error);
        }
    };
    let turn = Arc::new(AtomicU64::new(0));
    let load = {
        let observer = observer.clone();
        move || -> LoadFuture {
            let observer = observer.clone();
            let even = turn.fetch_add(1, Ordering::Relaxed).is_multiple_of(2);
            Box::pin(async move {
                if !even {
                    tokio::task::yield_now().await;
                    return placement_outcome(&observer);
                }
                observer
                    .ask(
                        Dest::Node(target),
                        KIND,
                        kxed_bench::small(),
                        Duration::from_secs(5),
                    )
                    .await
                    .map(|_| Outcome::Accepted)
                    .map_err(|error| format!("ask: {error:?}"))
            })
        }
    };
    let probe = {
        let (observer, extras) = (observer.clone(), extras.to_vec());
        async move {
            shutdown_all(&extras).await;
            while !observer.within_node_limit()
                || observer.resident_hosts().degraded_reason() == Some(DegradedReason::OverLimit)
            {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            observer
                .ask(
                    Dest::Node(target),
                    KIND,
                    kxed_bench::small(),
                    Duration::from_secs(5),
                )
                .await
                .map(drop)
                .map_err(|error| format!("{error:?}"))
        }
    };
    let plan = Plan {
        concurrency: 16,
        p99_limit: Duration::from_millis(50),
        overflow: Overflow::Rejects,
    };
    let report = saturate(window, plan, load, probe).await;
    shutdown_all(&nodes).await;
    report
}
