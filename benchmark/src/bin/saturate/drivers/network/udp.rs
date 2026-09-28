use super::client::{metric, IO_LIMIT};
use super::support::{reject_outcome, runtime_config, text, yielded};
use crate::run::{saturate, LoadFuture, Outcome, Overflow, Plan, Report};
use bytes::Bytes;
use kxed::{App, AppErr, Datagram, Reject, UdpCtx, Uid};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::UdpSocket;

/// 编译期固定的每 Runtime UDP 地址绑定数，不可配置。
const BINDING_CAPACITY: usize = 4_096;
const OVERFLOW_ADDRESSES: usize = 64;
/// 空闲解除可配置；调短后撤负载几秒内就能看到绑定到期、名额归还。
const IDLE_TIMEOUT: &str = "2s";

fn address(port_base: u16, index: usize) -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], port_base + index as u16))
}

fn uids(prefix: &str, count: usize) -> Arc<Vec<Uid>> {
    Arc::new(
        (0..count)
            .map(|index| Uid(Bytes::from(format!("{prefix}-{index}"))))
            .collect(),
    )
}

/// 从一个真实入站数据报取得 `UdpCtx`，之后用公开的 `bind_addr` 为任意来源地址登记绑定。
async fn udp_ctx(addr: SocketAddr, slot: &Arc<Mutex<Option<UdpCtx>>>) -> Result<UdpCtx, String> {
    let socket = UdpSocket::bind("127.0.0.1:0").await.map_err(text)?;
    socket.send_to(b"hello", addr).await.map_err(text)?;
    let mut reply = [0_u8; 16];
    tokio::time::timeout(IO_LIMIT, socket.recv_from(&mut reply))
        .await
        .map_err(|_| "the UDP handler did not reply".to_owned())?
        .map_err(text)?;
    slot.lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .clone()
        .ok_or_else(|| "the UDP handler did not publish its context".to_owned())
}

/// 4096 个地址绑定持续续期、另有 64 个新地址不断申请；绑定只按新地址计数，所以续期全部接纳、新地址全部 `Busy`。
pub(crate) async fn udp_bindings(window: Duration) -> Result<Report, String> {
    let slot: Arc<Mutex<Option<UdpCtx>>> = Arc::default();
    let published = slot.clone();
    let running = App::new()
        .runtime_config(runtime_config(&[(
            "server.udp.idle_timeout",
            IDLE_TIMEOUT,
        )])?)
        .on_udp(move |packet: Datagram, ctx: UdpCtx| {
            let published = published.clone();
            async move {
                published
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .get_or_insert_with(|| ctx.clone());
                ctx.reply_bytes(packet.src, packet.bytes)
                    .map_err(AppErr::from)
            }
        })
        .start()
        .await
        .map_err(text)?;
    let udp = running
        .udp_addr()
        .ok_or("the business UDP listener did not start")?;
    let http = running.http_addr();
    let ctx = udp_ctx(udp, &slot).await?;
    let held = uids("held", BINDING_CAPACITY);
    let extra = uids("extra", OVERFLOW_ADDRESSES + 1);
    for (index, uid) in held.iter().enumerate() {
        ctx.bind_addr(address(20_000, index), uid.clone())
            .map_err(|error| format!("binding {index}: {error:?}"))?;
    }
    let turn = Arc::new(AtomicUsize::new(0));
    let load = {
        let (ctx, held, extra) = (ctx.clone(), held.clone(), extra.clone());
        move || -> LoadFuture {
            let step = turn.fetch_add(1, Ordering::Relaxed);
            let outcome = if step.is_multiple_of(2) {
                let index = (step / 2) % BINDING_CAPACITY;
                match ctx.bind_addr(address(20_000, index), held[index].clone()) {
                    Ok(()) => Ok(Outcome::Accepted),
                    Err(error) => Err(format!("refreshing held binding {index}: {error:?}")),
                }
            } else {
                let index = (step / 2) % OVERFLOW_ADDRESSES;
                match reject_outcome(ctx.bind_addr(address(30_000, index), extra[index].clone())) {
                    Ok(Outcome::Accepted) => {
                        Err(format!("a binding beyond {BINDING_CAPACITY} was admitted"))
                    }
                    other => other,
                }
            };
            Box::pin(yielded(outcome))
        }
    };
    let probe = {
        let (ctx, extra) = (ctx.clone(), extra.clone());
        async move {
            let fresh = address(30_000, OVERFLOW_ADDRESSES);
            loop {
                match ctx.bind_addr(fresh, extra[OVERFLOW_ADDRESSES].clone()) {
                    Ok(()) => break,
                    Err(Reject::Busy) => tokio::time::sleep(Duration::from_millis(20)).await,
                    Err(error) => return Err(format!("{error:?}")),
                }
            }
            let series = "kxed_udp_binding_admission_reject_total{reason=\"capacity\"}";
            if metric(http, series).await? == 0 {
                return Err("no UDP binding was rejected for capacity".to_owned());
            }
            Ok(())
        }
    };
    let plan = Plan {
        concurrency: 16,
        p99_limit: Duration::from_millis(50),
        overflow: Overflow::Rejects,
    };
    let report = saturate(window, plan, load, probe).await;
    drop(ctx);
    slot.lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .take();
    running.shutdown().await.map_err(text)?;
    report
}
