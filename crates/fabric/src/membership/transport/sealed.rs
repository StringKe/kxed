//! 每个 gossip datagram 都经 AEAD 封装（见 seal）：chitchat delta 的版本号、删除标记与 reset
//! 不持 PSK 就无法伪造或读取。chitchat 0.13 的报文编解码是 crate 私有，只能经它自己的
//! UdpSocket 在回环上转一次取得字节。

use super::replay::ReplayWindow;
use super::seal::{open, Dropped, GossipSealer, HEADER_LEN, OVERHEAD};
use super::GossipAuthCounters;
use anyhow::Context;
use async_trait::async_trait;
use chitchat::transport::{RecvOutcome, SendOutcome, Socket, UdpSocket};
use chitchat::ChitchatEnvelope;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::{timeout, timeout_at, Instant};

const LOOPBACK: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
/// IPv4 UDP 载荷上限；chitchat 按同一上限切 delta，封装开销要从里面扣。
const MAX_DATAGRAM: usize = 65_507;
const CODEC_TIMEOUT: Duration = Duration::from_secs(1);

/// 已交给 codec、输出还没取回的一次解码。存在 socket 上而不是 recv 的栈上：
/// chitchat 在 select 里丢弃 recv future，下一次 recv 必须接着取这份输出，不能把它配给下一个来源地址。
#[derive(Clone, Copy)]
struct PendingDecode {
    from_addr: SocketAddr,
    num_bytes: usize,
    deadline: Instant,
}

pub(super) struct SealedSocket {
    wire: tokio::net::UdpSocket,
    codec: UdpSocket,
    codec_addr: SocketAddr,
    tap: tokio::net::UdpSocket,
    tap_addr: SocketAddr,
    sealer: GossipSealer,
    replay: ReplayWindow,
    counters: Arc<GossipAuthCounters>,
    buf: Box<[u8]>,
    decoding: Option<PendingDecode>,
    encoding: bool,
}

impl SealedSocket {
    pub(super) async fn open(
        listen_addr: SocketAddr,
        sealer: GossipSealer,
        replay: ReplayWindow,
        counters: Arc<GossipAuthCounters>,
    ) -> anyhow::Result<Self> {
        let wire = tokio::net::UdpSocket::bind(listen_addr)
            .await
            .with_context(|| format!("failed to bind to {listen_addr}/UDP for gossip"))?;
        let codec = UdpSocket::open(LOOPBACK).await?;
        let tap = tokio::net::UdpSocket::bind(LOOPBACK)
            .await
            .context("failed to bind the gossip codec tap")?;
        Ok(Self {
            codec_addr: codec.local_addr()?,
            tap_addr: tap.local_addr()?,
            wire,
            codec,
            tap,
            sealer,
            replay,
            counters,
            buf: vec![0; HEADER_LEN + MAX_DATAGRAM + OVERHEAD].into_boxed_slice(),
            decoding: None,
            encoding: false,
        })
    }

    /// 换一个 tap 端口：被放弃的编解码输出仍带旧 tap 地址，按来源地址过滤时全部落空，不会配给下一次请求。
    fn rotate_tap(&mut self) -> io::Result<()> {
        let socket = std::net::UdpSocket::bind(LOOPBACK)?;
        socket.set_nonblocking(true)?;
        let tap = tokio::net::UdpSocket::from_std(socket)?;
        self.tap_addr = tap.local_addr()?;
        self.tap = tap;
        self.decoding = None;
        self.encoding = false;
        Ok(())
    }

    /// codec 输出直接落在 header 之后，原地加密不再拷贝。
    async fn encode(&mut self, envelope: ChitchatEnvelope) -> anyhow::Result<usize> {
        if self.encoding {
            self.rotate_tap()
                .context("failed to replace the gossip codec tap")?;
        }
        self.encoding = true;
        self.codec.send(self.tap_addr, envelope).await?;
        loop {
            let received = self.tap.recv_from(&mut self.buf[HEADER_LEN..]);
            let (len, from) = timeout(CODEC_TIMEOUT, received)
                .await
                .context("gossip encode timed out")??;
            if from == self.codec_addr {
                self.encoding = false;
                return Ok(len);
            }
        }
    }

    /// 同一个 tap 上至多一次在途解码，当前 tap 地址来的输出一定属于它。`send_to` 返回与登记
    /// 之间没有 await，future 被丢弃时要么没发出，要么已经登记。
    async fn start_decode(&mut self, payload_len: usize, pending: PendingDecode) {
        let request = &self.buf[HEADER_LEN..HEADER_LEN + payload_len];
        match self.tap.send_to(request, self.codec_addr).await {
            Ok(_) => self.decoding = Some(pending),
            Err(error) => tracing::debug!(%error, "gossip decode request was not queued"),
        }
    }

    /// codec 丢弃无效载荷时没有输出，超时后换 tap，迟到的输出不会再被当成后一次解码的结果。
    async fn finish_decode(&mut self) -> anyhow::Result<Option<RecvOutcome>> {
        let Some(pending) = self.decoding else {
            return Ok(None);
        };
        loop {
            match timeout_at(pending.deadline, self.codec.recv()).await {
                Ok(Ok(outcome)) if outcome.from_addr == self.tap_addr => {
                    self.decoding = None;
                    return Ok(Some(RecvOutcome {
                        from_addr: pending.from_addr,
                        envelope: outcome.envelope,
                        num_bytes_received: pending.num_bytes,
                    }));
                }
                Ok(Ok(_)) => continue,
                Ok(Err(_)) | Err(_) => {
                    self.rotate_tap()
                        .context("failed to replace the gossip codec tap")?;
                    return Ok(None);
                }
            }
        }
    }
}

#[async_trait]
impl Socket for SealedSocket {
    fn local_addr(&self) -> anyhow::Result<SocketAddr> {
        self.wire
            .local_addr()
            .context("failed to get UDP socket address")
    }

    async fn send(
        &mut self,
        to: SocketAddr,
        envelope: ChitchatEnvelope,
    ) -> anyhow::Result<SendOutcome> {
        let len = self.encode(envelope).await?;
        anyhow::ensure!(
            len + OVERHEAD <= MAX_DATAGRAM,
            "gossip message of {len} bytes exceeds the sealed datagram limit"
        );
        let sealed = self.sealer.seal(&mut self.buf, len);
        let num_bytes_sent = self
            .wire
            .send_to(&self.buf[..sealed], to)
            .await
            .context("failed to send chitchat message to peer")?;
        Ok(SendOutcome { num_bytes_sent })
    }

    /// chitchat 要求 recv 可取消：每个 await 点被丢弃后，状态都留在 `decoding` 里由下一次 recv 接续。
    async fn recv(&mut self) -> anyhow::Result<RecvOutcome> {
        loop {
            if let Some(outcome) = self.finish_decode().await? {
                return Ok(outcome);
            }
            let (len, from_addr) = match self.wire.recv_from(&mut self.buf).await {
                Ok(received) => received,
                Err(error) if transient(&error) => continue,
                Err(error) => return Err(error).context("fatal UDP recv error"),
            };
            let payload_len = match open(self.sealer.keys(), &mut self.replay, &mut self.buf, len) {
                Ok((payload_len, slot)) => {
                    self.counters.accepts[slot as usize].fetch_add(1, Ordering::Relaxed);
                    payload_len
                }
                Err(Dropped::KeyMismatch) => {
                    self.counters.rejects.fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                Err(Dropped::VersionMismatch) => {
                    self.counters
                        .version_mismatches
                        .fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                Err(Dropped::Foreign) => {
                    #[cfg(test)]
                    self.counters.foreign.fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                Err(Dropped::Forged | Dropped::Replayed) => continue,
            };
            let pending = PendingDecode {
                from_addr,
                num_bytes: len,
                deadline: Instant::now() + CODEC_TIMEOUT,
            };
            self.start_decode(payload_len, pending).await;
        }
    }
}

fn transient(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::OutOfMemory
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::ConnectionRefused
    )
}
