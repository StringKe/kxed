//! 面向请求-响应集群协议（如 Raft 共识）的加密 TCP 连接池。
//! 复用 [`SecureStream`]，在既有连接故障时自动关闭并重连握手一次。

use super::{handshake, HandshakeProfile, HandshakeRole, PskKeyring, SecureStream};
use bytes::Bytes;
use std::collections::HashMap;
use std::hash::Hash;
use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::Mutex;

/// 按对等节点标识维护单槽位复用加密长连接的连接池。
pub struct PeerStreamPool<Id> {
    profile: HandshakeProfile,
    keyring: PskKeyring,
    max_frame_bytes: usize,
    slots: Mutex<HashMap<Id, Arc<Mutex<Option<SecureStream>>>>>,
}

impl<Id: Eq + Hash + Clone> PeerStreamPool<Id> {
    pub fn new(profile: HandshakeProfile, keyring: PskKeyring, max_frame_bytes: usize) -> Self {
        Self {
            profile,
            keyring,
            max_frame_bytes,
            slots: Mutex::new(HashMap::new()),
        }
    }

    async fn slot(&self, peer_id: Id) -> Arc<Mutex<Option<SecureStream>>> {
        let mut map = self.slots.lock().await;
        map.entry(peer_id)
            .or_insert_with(|| Arc::new(Mutex::new(None)))
            .clone()
    }

    /// 主动驱逐指定对等节点的缓存连接（例如对端地址发生变更时）。
    pub async fn evict(&self, peer_id: &Id) {
        let slot = {
            let map = self.slots.lock().await;
            map.get(peer_id).cloned()
        };
        if let Some(slot) = slot {
            *slot.lock().await = None;
        }
    }

    /// 向对等节点发送一条加密长度前缀帧并读取响应帧，自动复用长连接并在首轮失败时重连一次。
    pub async fn request(
        &self,
        peer_id: Id,
        addr: SocketAddr,
        payload: &[u8],
        timeout: Duration,
    ) -> io::Result<Bytes> {
        let slot = self.slot(peer_id).await;
        let fut = async {
            let mut guard = slot.lock().await;
            if let Some(stream) = guard.as_mut() {
                match self.exchange(stream, payload).await {
                    Ok(resp) => return Ok(resp),
                    Err(_) => {
                        *guard = None;
                    }
                }
            }

            let tcp = TcpStream::connect(addr).await?;
            let mut stream =
                handshake(tcp, &self.profile, &self.keyring, HandshakeRole::Initiator).await?;
            let result = self.exchange(&mut stream, payload).await;
            if result.is_ok() {
                *guard = Some(stream);
            }
            result
        };

        tokio::time::timeout(timeout, fut)
            .await
            .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "cluster rpc timed out"))?
    }

    async fn exchange(&self, stream: &mut SecureStream, payload: &[u8]) -> io::Result<Bytes> {
        stream.send_frame(payload, self.max_frame_bytes).await?;
        stream.recv_frame(self.max_frame_bytes).await
    }
}
