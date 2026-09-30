//! 报文 MAC：chitchat delta 的版本号、删除标记与 reset 不在 kv MAC 覆盖内，不在报文层
//! 挡住，不持 PSK 的一方就能删除真实成员的 kv 并钉高版本。chitchat 0.13 的报文编解码
//! 是 crate 私有，只能经它自己的 UdpSocket 在回环上转一次取得字节。

use super::{MismatchCounter, PSK_SUFFIX_HEX};
use crate::auth::{AuthKey, MAC_LEN};
use anyhow::Context;
use async_trait::async_trait;
use chitchat::transport::{RecvOutcome, SendOutcome, Socket, UdpSocket};
use chitchat::ChitchatEnvelope;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;
use tokio::time::{timeout, timeout_at, Instant};

const PACKET_CONTEXT: &[u8] = b"kxed-fabric-gossip-packet-v1";
const LOOPBACK: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
const MAX_DATAGRAM: usize = 65_507;
const CODEC_TIMEOUT: Duration = Duration::from_secs(1);
const SYN_HEADER: [u8; 2] = 45_139u16.to_le_bytes();
const SYN_TYPE: u8 = 0;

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
    key: AuthKey,
    mismatch: MismatchCounter,
    buf: Box<[u8]>,
    decoding: Option<PendingDecode>,
    encoding: bool,
}

impl SealedSocket {
    pub(super) async fn open(
        listen_addr: SocketAddr,
        key: AuthKey,
        mismatch: MismatchCounter,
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
            key,
            mismatch,
            buf: vec![0; MAX_DATAGRAM + MAC_LEN].into_boxed_slice(),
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

    async fn encode(&mut self, envelope: ChitchatEnvelope) -> anyhow::Result<usize> {
        if self.encoding {
            self.rotate_tap()
                .context("failed to replace the gossip codec tap")?;
        }
        self.encoding = true;
        self.codec.send(self.tap_addr, envelope).await?;
        loop {
            let (len, from) = timeout(CODEC_TIMEOUT, self.tap.recv_from(&mut self.buf))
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
        let request = &self.buf[..payload_len];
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

    fn verified(&self, len: usize) -> Option<usize> {
        let split = len.checked_sub(MAC_LEN)?;
        let (payload, mac) = self.buf[..len].split_at(split);
        let input = packet_input(&self.mismatch.derived, payload);
        self.key
            .verify_mac(&input, mac.try_into().ok()?)
            .then_some(split)
    }

    /// 持不同 PSK 或没有 PSK 的一方发来的 Syn 可能带也可能不带尾部 MAC，两种切法都试；
    /// 只读 Syn 末尾的 cluster_id，不把未认证字节交给 chitchat 解码。
    fn count_unauthenticated(&self, len: usize) {
        let datagram = &self.buf[..len];
        let stripped = len.checked_sub(MAC_LEN).map(|split| &datagram[..split]);
        for candidate in [Some(datagram), stripped].into_iter().flatten() {
            if let Some(cluster_id) = syn_cluster_id(candidate, &self.mismatch.configured) {
                self.mismatch.count_cluster(cluster_id);
                return;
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
        let mac = self
            .key
            .compute_mac(&packet_input(&self.mismatch.derived, &self.buf[..len]));
        self.buf[len..len + MAC_LEN].copy_from_slice(&mac);
        let num_bytes_sent = self
            .wire
            .send_to(&self.buf[..len + MAC_LEN], to)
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
            let Some(payload_len) = self.verified(len) else {
                self.count_unauthenticated(len);
                continue;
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

fn packet_input(cluster_id: &str, payload: &[u8]) -> Vec<u8> {
    let mut input = Vec::with_capacity(PACKET_CONTEXT.len() + cluster_id.len() + 1 + payload.len());
    input.extend_from_slice(PACKET_CONTEXT);
    input.extend_from_slice(cluster_id.as_bytes());
    input.push(0);
    input.extend_from_slice(payload);
    input
}

/// Syn 的线格式是 magic、版本、类型、digest，最后是 u16 长度前缀的 cluster_id；
/// 只认本集群名本身或本集群名加 `:` 与 PSK 后缀两种长度。
fn syn_cluster_id<'a>(datagram: &'a [u8], configured: &str) -> Option<&'a str> {
    if datagram.get(..2)? != SYN_HEADER || *datagram.get(3)? != SYN_TYPE {
        return None;
    }
    [configured.len(), configured.len() + 1 + PSK_SUFFIX_HEX]
        .into_iter()
        .find_map(|len| {
            let start = datagram.len().checked_sub(len)?;
            let prefix = datagram.get(start.checked_sub(2)?..start)?;
            (prefix == (len as u16).to_le_bytes())
                .then(|| std::str::from_utf8(&datagram[start..]).ok())
                .flatten()
        })
}

fn transient(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::OutOfMemory
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::ConnectionRefused
    )
}
