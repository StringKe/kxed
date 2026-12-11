//! 面向请求-响应集群协议（如 Raft 共识）的加密 TCP 连接池。
//! 复用 [`SecureStream`]，按对等节点维护有界空闲连接池，借还仅短持锁，避免跨 `.await` 阻塞并发请求。

use super::{handshake, HandshakeProfile, HandshakeRole, PskKeyring, SecureStream};
use bytes::Bytes;
use std::collections::{HashMap, VecDeque};
use std::hash::Hash;
use std::io;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::Semaphore;

const DEFAULT_MAX_CONNS_PER_PEER: usize = 8;

struct PeerPool {
    permits: Semaphore,
    idle: StdMutex<VecDeque<SecureStream>>,
    max_idle: usize,
    evicted: AtomicBool,
}

impl PeerPool {
    fn new(max_conns: usize) -> Self {
        Self {
            permits: Semaphore::new(max_conns),
            idle: StdMutex::new(VecDeque::with_capacity(max_conns)),
            max_idle: max_conns,
            evicted: AtomicBool::new(false),
        }
    }

    fn pop_idle(&self) -> Option<SecureStream> {
        self.idle
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pop_front()
    }

    fn push_idle(&self, stream: SecureStream) {
        if self.evicted.load(Ordering::Acquire) {
            return;
        }
        let mut queue = self.idle.lock().unwrap_or_else(|e| e.into_inner());
        if queue.len() < self.max_idle && !self.evicted.load(Ordering::Acquire) {
            queue.push_back(stream);
        }
    }

    fn evict(&self) {
        self.evicted.store(true, Ordering::Release);
        self.idle.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

/// 按对等节点标识维护有界并发加密长连接的连接池。
pub struct PeerStreamPool<Id> {
    profile: HandshakeProfile,
    keyring: PskKeyring,
    max_frame_bytes: usize,
    max_conns_per_peer: usize,
    slots: StdMutex<HashMap<Id, Arc<PeerPool>>>,
}

impl<Id: Eq + Hash + Clone> PeerStreamPool<Id> {
    pub fn new(profile: HandshakeProfile, keyring: PskKeyring, max_frame_bytes: usize) -> Self {
        Self {
            profile,
            keyring,
            max_frame_bytes,
            max_conns_per_peer: DEFAULT_MAX_CONNS_PER_PEER,
            slots: StdMutex::new(HashMap::new()),
        }
    }

    /// 配置单个对等节点允许的最大并发连接数（最小为 1，默认 8）。
    #[must_use]
    pub fn with_max_conns_per_peer(mut self, max_conns: usize) -> Self {
        self.max_conns_per_peer = max_conns.max(1);
        self
    }

    fn slot(&self, peer_id: Id) -> Arc<PeerPool> {
        let mut map = self.slots.lock().unwrap_or_else(|e| e.into_inner());
        map.entry(peer_id)
            .or_insert_with(|| Arc::new(PeerPool::new(self.max_conns_per_peer)))
            .clone()
    }

    /// 主动驱逐指定对等节点的缓存连接并移除槽位（例如对端地址发生变更或节点下线时）。
    pub async fn evict(&self, peer_id: &Id) {
        let slot = {
            let mut map = self.slots.lock().unwrap_or_else(|e| e.into_inner());
            map.remove(peer_id)
        };
        if let Some(slot) = slot {
            slot.evict();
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
        let slot = self.slot(peer_id);
        let fut = async {
            let _permit = slot
                .permits
                .acquire()
                .await
                .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "peer pool closed"))?;
            if let Some(mut stream) = slot.pop_idle() {
                if let Ok(resp) = self.exchange(&mut stream, payload).await {
                    slot.push_idle(stream);
                    return Ok(resp);
                }
            }

            let tcp = TcpStream::connect(addr).await?;
            let mut stream =
                handshake(tcp, &self.profile, &self.keyring, HandshakeRole::Initiator).await?;
            let result = self.exchange(&mut stream, payload).await;
            if result.is_ok() {
                slot.push_idle(stream);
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

#[cfg(test)]
mod tests {
    use super::PeerStreamPool;
    use crate::cluster_transport::{
        handshake, HandshakeProfile, HandshakeRole, PskKey, PskKeyring,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::net::TcpListener;
    use tokio::sync::Barrier;

    #[tokio::test]
    async fn evict_removes_slot_entry_from_map() {
        let keyring = PskKeyring::single(PskKey::from_raw([7u8; 32]));
        let profile = HandshakeProfile::new(*b"TEST", 1, b"test-prologue");
        let pool = PeerStreamPool::<u64>::new(profile, keyring, 1024);

        let _ = pool.slot(42);
        assert_eq!(pool.slots.lock().unwrap().len(), 1);

        pool.evict(&42).await;
        assert!(pool.slots.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn concurrent_requests_to_same_peer_do_not_serialize_on_lock() {
        let keyring = PskKeyring::single(PskKey::from_raw([9u8; 32]));
        let profile = HandshakeProfile::new(*b"TEST", 1, b"pool-conc-test");
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let barrier = Arc::new(Barrier::new(2));
        let accepted = Arc::new(AtomicUsize::new(0));
        let server_profile = profile;
        let server_keyring = keyring.clone();
        let server_barrier = Arc::clone(&barrier);
        let server_accepted = Arc::clone(&accepted);
        let server = tokio::spawn(async move {
            loop {
                let Ok((tcp, _)) = listener.accept().await else {
                    break;
                };
                server_accepted.fetch_add(1, Ordering::SeqCst);
                let p = server_profile;
                let k = server_keyring.clone();
                let b = Arc::clone(&server_barrier);
                tokio::spawn(async move {
                    let mut stream = handshake(tcp, &p, &k, HandshakeRole::Responder)
                        .await
                        .unwrap();
                    while let Ok(req) = stream.recv_frame(1024).await {
                        if req.as_ref() == b"sync" {
                            b.wait().await;
                        }
                        if stream.send_frame(&req, 1024).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });

        let pool = PeerStreamPool::<u64>::new(profile, keyring, 1024).with_max_conns_per_peer(4);
        let (r1, r2) = tokio::join!(
            pool.request(1, addr, b"sync", Duration::from_secs(2)),
            pool.request(1, addr, b"sync", Duration::from_secs(2))
        );
        assert_eq!(r1.unwrap().as_ref(), b"sync");
        assert_eq!(r2.unwrap().as_ref(), b"sync");
        assert_eq!(accepted.load(Ordering::SeqCst), 2);

        // 第三次请求复用空闲连接，不再新建 TCP 连接
        let r3 = pool
            .request(1, addr, b"reuse", Duration::from_secs(2))
            .await
            .unwrap();
        assert_eq!(r3.as_ref(), b"reuse");
        assert_eq!(accepted.load(Ordering::SeqCst), 2);

        server.abort();
    }
}
