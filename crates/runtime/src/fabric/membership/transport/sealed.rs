//! 每个 gossip datagram 都经 AEAD 封装（见 seal）：chitchat delta 的版本号、删除标记与 reset 不持 PSK 就无法伪造或读取。chitchat 报文直接在进程内存编解码，不绑定任何回环辅助端口。

use super::replay::ReplayWindow;
use super::seal::{open, Dropped, GossipSealer, HEADER_LEN, OVERHEAD};
use super::GossipAuthCounters;
use anyhow::Context;
use async_trait::async_trait;
use chitchat::transport::{RecvOutcome, SendOutcome, Socket};
use chitchat::ChitchatEnvelope;
use std::io;
use std::net::SocketAddr;
use std::sync::atomic::Ordering;
use std::sync::Arc;

/// IPv4 UDP 载荷上限；chitchat 按扣除封装开销后的同一上限切 delta。
pub(super) const MAX_DATAGRAM: usize = 65_507;
const _: () = assert!(chitchat::MAX_UDP_DATAGRAM_PAYLOAD_SIZE + OVERHEAD == MAX_DATAGRAM);

pub(super) struct SealedSocket {
    pub(super) wire: tokio::net::UdpSocket,
    pub(super) sealer: GossipSealer,
    pub(super) replay: ReplayWindow,
    pub(super) counters: Arc<GossipAuthCounters>,
    pub(super) plain: Vec<u8>,
    pub(super) buf: Box<[u8]>,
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
        Ok(Self {
            wire,
            sealer,
            replay,
            counters,
            plain: Vec::with_capacity(chitchat::MAX_UDP_DATAGRAM_PAYLOAD_SIZE),
            buf: vec![0; MAX_DATAGRAM].into_boxed_slice(),
        })
    }

    pub(super) fn seal_envelope(&mut self, envelope: &ChitchatEnvelope) -> anyhow::Result<usize> {
        self.plain.clear();
        envelope.serialize(&mut self.plain);
        let len = self.plain.len();
        anyhow::ensure!(
            len + OVERHEAD <= MAX_DATAGRAM,
            "gossip message of {len} bytes exceeds the sealed datagram limit"
        );
        self.buf[HEADER_LEN..HEADER_LEN + len].copy_from_slice(&self.plain);
        Ok(self.sealer.seal(&mut self.buf, len))
    }

    pub(super) fn open_datagram(
        &mut self,
        from_addr: SocketAddr,
        len: usize,
    ) -> Option<RecvOutcome> {
        let payload_len = match open(self.sealer.keys(), &mut self.replay, &mut self.buf, len) {
            Ok((payload_len, slot)) => {
                self.counters.accepts[slot as usize].fetch_add(1, Ordering::Relaxed);
                payload_len
            }
            Err(Dropped::KeyMismatch) => {
                self.counters.rejects.fetch_add(1, Ordering::Relaxed);
                return None;
            }
            Err(Dropped::VersionMismatch) => {
                self.counters
                    .version_mismatches
                    .fetch_add(1, Ordering::Relaxed);
                return None;
            }
            Err(Dropped::Foreign) => {
                #[cfg(test)]
                self.counters.foreign.fetch_add(1, Ordering::Relaxed);
                return None;
            }
            Err(Dropped::Forged | Dropped::Replayed) => return None,
        };
        let mut plain = &self.buf[HEADER_LEN..HEADER_LEN + payload_len];
        match ChitchatEnvelope::deserialize(&mut plain) {
            Ok(envelope) if plain.is_empty() => Some(RecvOutcome {
                from_addr,
                envelope,
                num_bytes_received: len,
            }),
            Ok(_) => {
                tracing::debug!(
                    trailing_len = plain.len(),
                    from = %from_addr,
                    "dropping chitchat payload with trailing bytes"
                );
                None
            }
            Err(error) => {
                tracing::debug!(
                    payload_len,
                    from = %from_addr,
                    %error,
                    "dropping invalid chitchat payload"
                );
                None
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
        let sealed = self.seal_envelope(&envelope)?;
        let num_bytes_sent = self
            .wire
            .send_to(&self.buf[..sealed], to)
            .await
            .context("failed to send chitchat message to peer")?;
        Ok(SendOutcome { num_bytes_sent })
    }

    /// 唯一 await 点是取消安全的 `wire.recv_from`，解密与反序列化均在当前栈帧内同步完成。
    async fn recv(&mut self) -> anyhow::Result<RecvOutcome> {
        loop {
            let (len, from_addr) = match self.wire.recv_from(&mut self.buf).await {
                Ok(received) => received,
                Err(error) if transient(&error) => continue,
                Err(error) => return Err(error).context("fatal UDP recv error"),
            };
            if let Some(outcome) = self.open_datagram(from_addr, len) {
                return Ok(outcome);
            }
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
