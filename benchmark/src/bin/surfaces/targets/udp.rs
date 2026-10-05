use super::support::{payload, runtime_config, text};
use crate::load::{CallFuture, Client, Outcome, StopFuture, Target};
use kxed::{App, AppErr, Udp, UdpService};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::UdpSocket;

const PAYLOAD_BYTES: usize = 64;
/// UDP 没有显式拒绝通道，丢包只能表现为超时；1s 远高于回环 RTT，超时一律计为错误而不是静默跳过。
const DATAGRAM_LIMIT: Duration = Duration::from_secs(1);

/// kxed 模式经业务 UDP handler 用 `reply_bytes` 回显；tokio 模式是单个裸 `UdpSocket` 的 recv/send 循环，只差框架的入站分发与出站写队列。
pub(super) async fn setup(mode: String) -> Result<Target, String> {
    let (addr, stop): (SocketAddr, StopFuture) = match mode.as_str() {
        "kxed" => {
            let running = App::new()
                .runtime_config(runtime_config(&[])?)
                .udp(
                    "main",
                    UdpService::new(|packet: Udp| async move {
                        packet
                            .reply_bytes(packet.bytes().clone())
                            .map_err(AppErr::from)
                    }),
                )
                .start()
                .await
                .map_err(text)?;
            let addr = running
                .udp_addr("main")
                .ok_or("business UDP listener is disabled")?;
            (
                addr,
                Box::pin(async move { running.shutdown().await.map_err(text) }),
            )
        }
        "tokio" => {
            let socket = UdpSocket::bind("127.0.0.1:0").await.map_err(text)?;
            let addr = socket.local_addr().map_err(text)?;
            let server = tokio::spawn(echo(socket));
            (
                addr,
                Box::pin(async move {
                    server.abort();
                    Ok(())
                }),
            )
        }
        other => return Err(format!("S8 has no mode {other}")),
    };
    let stale = Arc::new(AtomicU64::new(0));
    let counted = stale.clone();
    let open = move || -> crate::load::OpenFuture {
        let stale = stale.clone();
        Box::pin(async move {
            let socket = UdpSocket::bind("127.0.0.1:0").await.map_err(text)?;
            socket.connect(addr).await.map_err(text)?;
            Ok(Box::new(Echo {
                socket,
                sequence: 0,
                buffer: vec![0; 2048],
                stale,
            }) as Box<dyn Client>)
        })
    };
    Ok(Target::new(open, stop).with_extras(move || {
        BTreeMap::from([(
            "stale_datagrams".to_string(),
            counted.load(Ordering::Relaxed) as f64,
        )])
    }))
}

async fn echo(socket: UdpSocket) {
    let mut buffer = vec![0_u8; 2048];
    while let Ok((len, src)) = socket.recv_from(&mut buffer).await {
        if socket.send_to(&buffer[..len], src).await.is_err() {
            break;
        }
    }
}

struct Echo {
    socket: UdpSocket,
    sequence: u64,
    buffer: Vec<u8>,
    stale: Arc<AtomicU64>,
}

impl Echo {
    /// 前一次超时的应答可能迟到，序号更小的数据报只计数丢弃；序号更大或内容不符说明错位，按错误返回。
    async fn exchange(&mut self, request: &[u8]) -> Result<(), String> {
        self.socket.send(request).await.map_err(text)?;
        loop {
            let len = self.socket.recv(&mut self.buffer).await.map_err(text)?;
            let reply = &self.buffer[..len];
            let sequence = reply
                .get(..8)
                .and_then(|head| head.try_into().ok())
                .map(u64::from_le_bytes);
            match sequence {
                Some(sequence) if sequence < self.sequence => {
                    self.stale.fetch_add(1, Ordering::Relaxed);
                }
                _ if reply == request => return Ok(()),
                _ => {
                    return Err(format!(
                        "echo {} returned a different datagram",
                        self.sequence
                    ))
                }
            }
        }
    }
}

impl Client for Echo {
    fn call(&mut self) -> CallFuture<'_> {
        Box::pin(async move {
            self.sequence += 1;
            let sequence = self.sequence;
            let request = payload(sequence, PAYLOAD_BYTES);
            tokio::time::timeout(DATAGRAM_LIMIT, self.exchange(&request))
                .await
                .map_err(|_| format!("echo {sequence} lost or timed out"))??;
            Ok(Outcome::Accepted)
        })
    }
}
