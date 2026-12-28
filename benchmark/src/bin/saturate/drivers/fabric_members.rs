// 调整 RLIMIT_NOFILE 只有 libc FFI，std 没有安全封装。
#![allow(unsafe_code)]

use super::fabric_session::KIND;
use crate::run::{LoadFuture, Outcome, Overflow, Plan, Report, saturate};
use kxed_runtime::fabric::{
    DegradedReason, Dest, EchoHandler, FabricDetector, FabricHandle, FabricSettings, MAX_NODES,
    NodeId,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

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
                FabricSettings::with_ephemeral_ports().map_err(|error| error.to_string())?;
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
        if observer.chitchat_live() == CLUSTER as u64 && !observer.is_under_node_limit() {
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

/// 超限只让放置面 fail-closed，连接面仍接纳请求：放置判定必须是 `OverLimit`，同时 ask 照常往返。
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
            while !observer.is_under_node_limit()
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
