use super::client::{open_tcp, open_ws, slow_reader, slow_ws_reader};
use super::support::{
    raise_fd_limit, registry_app, reject_outcome, runtime_config, text, Conn, Registry,
};
use crate::run::{saturate, LoadFuture, Overflow, Plan, Report};
use bytes::Bytes;
use kxed::Reject;
use std::future::ready;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const READ_CHUNK: usize = 64 * 1024;
/// 读者每 50ms 只取 64KiB（约 1.3MB/s），远慢于发送方，队列持续顶在上限上又不断腾出名额。
const DESTINATION_READ_PAUSE: Duration = Duration::from_millis(50);
/// 进程余量低于 16MiB 时积压已达 256KiB 的连接不再入队，探针要一次放满 64MiB，每条连接至多 4 帧，因此需要 256 条。
/// 256 条各 1MiB 合计是进程预算的 4 倍，轮转发送先触发的仍是进程预算。
const PROCESS_CONNECTIONS: u32 = 256;
const PROCESS_READ_PAUSE: Duration = Duration::from_millis(100);
const PROCESS_BUDGET: usize = 64 * 1024 * 1024;
const TCP_FRAME: usize = 65_536;
/// WebSocket binary frame 连同帧头不得超过 64KiB，留出余量。
const WS_FRAME: usize = 60 * 1024;
const PROBE_RETRY: Duration = Duration::from_millis(200);

#[derive(Clone, Copy)]
pub(crate) enum Destination {
    TcpItems,
    TcpBytes,
    WebSocket,
}

impl Destination {
    /// 撤负载排空后必须一次性重新接纳的帧数：条数上限 256，或 1MiB 按帧长向下取整。
    fn payload_and_burst(self) -> (usize, usize) {
        match self {
            Self::TcpItems => (64, 256),
            Self::TcpBytes => (TCP_FRAME, 15),
            Self::WebSocket => (WS_FRAME, 16),
        }
    }
}

/// 反复尝试一整轮 burst：全部接纳才说明预算已完整归还；部分接纳的帧随读者继续排空。
async fn burst_until_accepted(
    targets: &[Conn],
    payload: &Bytes,
    frames: usize,
) -> Result<(), String> {
    let started = Instant::now();
    loop {
        let mut complete = true;
        for index in 0..frames {
            match targets[index % targets.len()].send_bytes(payload.clone()) {
                Ok(()) => {}
                Err(Reject::Busy) => {
                    complete = false;
                    break;
                }
                Err(error) => return Err(format!("{error:?}")),
            }
        }
        if complete {
            return Ok(());
        }
        if started.elapsed() > Duration::from_secs(8) {
            return Err(format!("{frames} frames were never admitted in one burst"));
        }
        tokio::time::sleep(PROBE_RETRY).await;
    }
}

/// 单条连接的 outbound 队列被持续顶满：小帧先撞 256 条，64KiB 帧先撞 1MiB。
pub(crate) async fn destination(window: Duration, kind: Destination) -> Result<Report, String> {
    let registry = Registry::default();
    let running = registry_app(registry.clone())
        .runtime_config(runtime_config(&[])?)
        .start()
        .await
        .map_err(text)?;
    let (stream, ctx) = match kind {
        Destination::WebSocket => open_ws(running.http_addr(), &registry, 0).await?,
        Destination::TcpItems | Destination::TcpBytes => {
            let addr = running
                .tcp_addr("main")
                .ok_or("the business TCP listener did not start")?;
            open_tcp(addr, &registry, 0).await?
        }
    };
    let reader = match kind {
        Destination::WebSocket => slow_ws_reader(stream, READ_CHUNK, DESTINATION_READ_PAUSE),
        Destination::TcpItems | Destination::TcpBytes => {
            slow_reader(stream, READ_CHUNK, DESTINATION_READ_PAUSE)
        }
    };
    let (size, burst) = kind.payload_and_burst();
    let payload = Bytes::from(vec![7_u8; size]);
    let load = {
        let (ctx, payload) = (ctx.clone(), payload.clone());
        move || -> LoadFuture { Box::pin(ready(reject_outcome(ctx.send_bytes(payload.clone())))) }
    };
    let probe = {
        let targets = [ctx.clone()];
        async move { burst_until_accepted(&targets, &payload, burst).await }
    };
    let plan = Plan {
        concurrency: 8,
        p99_limit: Duration::from_millis(50),
        overflow: Overflow::Rejects,
    };
    let report = saturate(window, plan, load, probe).await;
    reader.abort();
    drop(ctx);
    registry.clear();
    running.shutdown().await.map_err(text)?;
    report
}

/// 256 条慢读连接轮转接收 64KiB 帧，全部 WS/TCP/UDP outbound 共享的 64MiB 进程预算持续满载。
pub(crate) async fn process_outbound(window: Duration) -> Result<Report, String> {
    raise_fd_limit(2 * PROCESS_CONNECTIONS as u64 + 1_024)?;
    let registry = Registry::default();
    let running = registry_app(registry.clone())
        .runtime_config(runtime_config(&[])?)
        .start()
        .await
        .map_err(text)?;
    let addr = running
        .tcp_addr("main")
        .ok_or("the business TCP listener did not start")?;
    let mut readers = Vec::with_capacity(PROCESS_CONNECTIONS as usize);
    let mut targets = Vec::with_capacity(PROCESS_CONNECTIONS as usize);
    for id in 0..PROCESS_CONNECTIONS {
        let (stream, ctx) = open_tcp(addr, &registry, id).await?;
        readers.push(slow_reader(stream, READ_CHUNK, PROCESS_READ_PAUSE));
        targets.push(ctx);
    }
    let targets = Arc::new(targets);
    let payload = Bytes::from(vec![7_u8; TCP_FRAME]);
    let turn = Arc::new(AtomicUsize::new(0));
    let load = {
        let (targets, payload) = (targets.clone(), payload.clone());
        move || -> LoadFuture {
            let target = &targets[turn.fetch_add(1, Ordering::Relaxed) % targets.len()];
            Box::pin(ready(reject_outcome(target.send_bytes(payload.clone()))))
        }
    };
    let probe = {
        let targets = targets.clone();
        async move {
            let frames = PROCESS_BUDGET / (TCP_FRAME + 4) - 1;
            burst_until_accepted(&targets, &payload, frames).await
        }
    };
    let plan = Plan {
        concurrency: 32,
        p99_limit: Duration::from_millis(50),
        overflow: Overflow::Rejects,
    };
    let report = saturate(window, plan, load, probe).await;
    for reader in readers {
        reader.abort();
    }
    drop(targets);
    registry.clear();
    running.shutdown().await.map_err(text)?;
    report
}
