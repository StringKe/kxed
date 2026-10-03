use super::client::{metric, IO_LIMIT};
use super::support::{raise_fd_limit, runtime_config, text, yielded};
use crate::run::{saturate, LoadFuture, Outcome, Overflow, Plan, Report};
use bytes::Bytes;
use kxed::{App, AppErr, Datagram, Reject, UdpCtx, Uid};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::UdpSocket;
use tokio::sync::Mutex;

/// `server.udp.max_bindings` 的默认值。
const BINDING_CAPACITY: usize = 4_096;
const OVERFLOW_SOURCES: usize = 64;
/// 空闲解除可配置；调短后撤负载几秒内就能看到绑定到期、名额归还。
const IDLE_TIMEOUT: &str = "2s";
const BOUND: &[u8] = b"ok";
const BUSY: &[u8] = b"busy";

type Sources = Arc<Vec<Mutex<UdpSocket>>>;

/// 数据报正文即 uid：handler 只能绑定本数据报的来源，回 `ok` 或 `busy` 告诉客户端结果。
async fn bind_source(packet: Datagram, ctx: UdpCtx) -> Result<(), AppErr> {
    let reply = match ctx.bind(Uid(packet.bytes)) {
        Ok(()) => BOUND,
        Err(Reject::Busy) => BUSY,
        Err(other) => return Err(AppErr::from(other)),
    };
    ctx.reply_bytes(Bytes::from_static(reply))
        .map_err(AppErr::from)
}

async fn sources(count: usize) -> Result<Sources, String> {
    let mut sockets = Vec::with_capacity(count);
    for _ in 0..count {
        sockets.push(Mutex::new(
            UdpSocket::bind("127.0.0.1:0").await.map_err(text)?,
        ));
    }
    Ok(Arc::new(sockets))
}

/// 每个来源 socket 独占使用，应答不会串到另一个请求上。
async fn bind_from(socket: &UdpSocket, server: SocketAddr, uid: &str) -> Result<Outcome, String> {
    socket.send_to(uid.as_bytes(), server).await.map_err(text)?;
    let mut reply = [0_u8; 16];
    let (len, _) = tokio::time::timeout(IO_LIMIT, socket.recv_from(&mut reply))
        .await
        .map_err(|_| format!("binding {uid} got no reply within {IO_LIMIT:?}"))?
        .map_err(text)?;
    match &reply[..len] {
        BOUND => Ok(Outcome::Accepted),
        BUSY => Ok(Outcome::Rejected),
        other => Err(format!("binding {uid} got an unexpected reply {other:?}")),
    }
}

/// 4096 个来源 socket 持续续期、另有 64 个新来源不断申请；绑定只按新来源计数，所以续期全部接纳、新来源全部 `Busy`。
pub(crate) async fn udp_bindings(window: Duration) -> Result<Report, String> {
    raise_fd_limit((BINDING_CAPACITY + OVERFLOW_SOURCES) as u64 + 1_024)?;
    let running = App::new()
        .runtime_config(runtime_config(&[(
            "server.udp.idle_timeout",
            IDLE_TIMEOUT,
        )])?)
        .on_udp(bind_source)
        .start()
        .await
        .map_err(text)?;
    let udp = running
        .udp_addr()
        .ok_or("the business UDP listener did not start")?;
    let http = running.http_addr();
    let held = sources(BINDING_CAPACITY).await?;
    let extra = sources(OVERFLOW_SOURCES + 1).await?;
    for (index, socket) in held.iter().enumerate() {
        let outcome = bind_from(&*socket.lock().await, udp, &format!("held-{index}")).await?;
        if !matches!(outcome, Outcome::Accepted) {
            return Err(format!("binding held-{index} was rejected below capacity"));
        }
    }
    let turn = Arc::new(AtomicUsize::new(0));
    let load = {
        let (held, extra) = (held.clone(), extra.clone());
        move || -> LoadFuture {
            let (held, extra) = (held.clone(), extra.clone());
            let step = turn.fetch_add(1, Ordering::Relaxed);
            Box::pin(async move {
                let outcome = if step.is_multiple_of(2) {
                    let index = (step / 2) % BINDING_CAPACITY;
                    let socket = held[index].lock().await;
                    match bind_from(&socket, udp, &format!("held-{index}")).await? {
                        Outcome::Accepted => Ok(Outcome::Accepted),
                        _ => Err(format!("refreshing held binding {index} was rejected")),
                    }
                } else {
                    let index = (step / 2) % OVERFLOW_SOURCES;
                    let socket = extra[index].lock().await;
                    match bind_from(&socket, udp, &format!("extra-{index}")).await? {
                        Outcome::Accepted => {
                            Err(format!("a binding beyond {BINDING_CAPACITY} was admitted"))
                        }
                        other => Ok(other),
                    }
                };
                yielded(outcome).await
            })
        }
    };
    let probe = {
        let extra = extra.clone();
        async move {
            let socket = extra[OVERFLOW_SOURCES].lock().await;
            let uid = format!("extra-{OVERFLOW_SOURCES}");
            while !matches!(bind_from(&socket, udp, &uid).await?, Outcome::Accepted) {
                tokio::time::sleep(Duration::from_millis(20)).await;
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
    running.shutdown().await.map_err(text)?;
    report
}
