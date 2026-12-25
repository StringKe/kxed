//! 出站 UDP 请求-响应客户端，对称于入站 [`super::UdpService`]。
//! 提供按关联 ID 配对、定时重发、有界在途上限与 RAII 等待槽自动清理。

mod options;
#[cfg(test)]
mod tests;

pub use options::{UdpRpcCodec, UdpRpcError, UdpRpcOptions};

use std::collections::HashMap;
use std::hash::Hash;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use parking_lot::Mutex;
use tokio::net::UdpSocket;
use tokio::sync::{Semaphore, oneshot};
use tokio::task::JoinHandle;

type Waiters<Id, Resp> = Arc<Mutex<HashMap<Id, oneshot::Sender<Resp>>>>;

struct ReaderGuard(Option<JoinHandle<()>>);

impl Drop for ReaderGuard {
    fn drop(&mut self) {
        if let Some(handle) = self.0.take() {
            handle.abort();
        }
    }
}

struct WaiterGuard<Id: Eq + Hash + Clone, Resp> {
    waiters: Waiters<Id, Resp>,
    id: Id,
}

impl<Id: Eq + Hash + Clone, Resp> Drop for WaiterGuard<Id, Resp> {
    fn drop(&mut self) {
        self.waiters.lock().remove(&self.id);
    }
}

/// 绑定单一远端地址的出站 UDP 请求-响应客户端，支持并发多路复用与取消安全清理。
pub struct UdpRpcClient<C, Req, Resp>
where
    C: UdpRpcCodec<Req, Resp>,
{
    socket: Arc<UdpSocket>,
    local_addr: SocketAddr,
    codec: Arc<C>,
    options: UdpRpcOptions,
    waiters: Waiters<C::Id, Resp>,
    window: Arc<Semaphore>,
    next_id: Arc<AtomicU64>,
    _reader: Arc<ReaderGuard>,
    _marker: std::marker::PhantomData<fn(Req) -> Resp>,
}

impl<C, Req, Resp> Clone for UdpRpcClient<C, Req, Resp>
where
    C: UdpRpcCodec<Req, Resp>,
{
    fn clone(&self) -> Self {
        Self {
            socket: Arc::clone(&self.socket),
            local_addr: self.local_addr,
            codec: Arc::clone(&self.codec),
            options: self.options.clone(),
            waiters: Arc::clone(&self.waiters),
            window: Arc::clone(&self.window),
            next_id: Arc::clone(&self.next_id),
            _reader: Arc::clone(&self._reader),
            _marker: std::marker::PhantomData,
        }
    }
}

impl<C, Req, Resp> UdpRpcClient<C, Req, Resp>
where
    C: UdpRpcCodec<Req, Resp>,
    Req: 'static,
    Resp: Send + 'static,
{
    /// 绑定本地临时端口并连接至远端 UDP 地址，启动后台收包分发任务。
    pub async fn connect(
        target: SocketAddr,
        codec: C,
        options: UdpRpcOptions,
    ) -> Result<Self, UdpRpcError> {
        let local = options
            .local_bind
            .unwrap_or_else(|| default_local_bind(target));
        let socket = UdpSocket::bind(local).await?;
        socket.connect(target).await?;
        let local_addr = socket.local_addr()?;

        let socket = Arc::new(socket);
        let codec = Arc::new(codec);
        let waiters: Waiters<C::Id, Resp> = Arc::new(Mutex::new(HashMap::new()));
        let reader = tokio::spawn(read_replies(
            Arc::clone(&socket),
            Arc::clone(&codec),
            Arc::clone(&waiters),
            options.max_datagram_bytes,
        ));

        Ok(Self {
            socket,
            local_addr,
            codec,
            options: options.clone(),
            waiters,
            window: Arc::new(Semaphore::new(options.max_in_flight)),
            next_id: Arc::new(AtomicU64::new(1)),
            _reader: Arc::new(ReaderGuard(Some(reader))),
            _marker: std::marker::PhantomData,
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    pub fn in_flight(&self) -> usize {
        self.waiters.lock().len()
    }

    /// 使用显式关联 ID、重试次数与每次等待时长发送请求；取消或超时自动移除等待槽。
    pub async fn call_with_id(
        &self,
        id: C::Id,
        request: &Req,
        attempts: u32,
        wait_per_attempt: Duration,
    ) -> Result<Resp, UdpRpcError> {
        let attempts = attempts.max(1);
        let body = self
            .codec
            .encode(&id, request)
            .map_err(UdpRpcError::Codec)?;
        if body.len() > self.options.max_datagram_bytes {
            return Err(UdpRpcError::DatagramTooLarge {
                actual: body.len(),
                limit: self.options.max_datagram_bytes,
            });
        }

        let _permit = self
            .window
            .acquire()
            .await
            .map_err(|_| UdpRpcError::Closed)?;
        let (sender, mut receiver) = oneshot::channel();
        {
            let mut map = self.waiters.lock();
            if map.contains_key(&id) {
                return Err(UdpRpcError::DuplicateCorrelationId);
            }
            map.insert(id.clone(), sender);
        }
        let _guard = WaiterGuard {
            waiters: Arc::clone(&self.waiters),
            id,
        };

        for _ in 0..attempts {
            self.socket.send(&body).await?;
            if let Ok(reply) = tokio::time::timeout(wait_per_attempt, &mut receiver).await {
                return reply.map_err(|_| UdpRpcError::Closed);
            }
        }

        Err(UdpRpcError::Timeout {
            attempts,
            waited: wait_per_attempt.saturating_mul(attempts),
        })
    }
}

impl<C, Req, Resp> UdpRpcClient<C, Req, Resp>
where
    C: UdpRpcCodec<Req, Resp, Id = u64>,
    Req: 'static,
    Resp: Send + 'static,
{
    /// 分配自增 `u64` 关联 ID，按默认重发策略发送请求并等待回复。
    pub async fn call(&self, request: &Req) -> Result<Resp, UdpRpcError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.call_with_id(
            id,
            request,
            self.options.max_attempts,
            self.options.resend_interval,
        )
        .await
    }

    /// 分配自增 `u64` 关联 ID，只发一次并等待 `timeout`（适合非幂等或服务端写文件的 RPC）。
    pub async fn call_once_for(
        &self,
        request: &Req,
        timeout: Duration,
    ) -> Result<Resp, UdpRpcError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.call_with_id(id, request, 1, timeout).await
    }
}

fn default_local_bind(target: SocketAddr) -> SocketAddr {
    match target {
        SocketAddr::V4(v4) if v4.ip().is_loopback() => SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
        SocketAddr::V4(_) => SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)),
        SocketAddr::V6(v6) if v6.ip().is_loopback() => SocketAddr::from((Ipv6Addr::LOCALHOST, 0)),
        SocketAddr::V6(_) => SocketAddr::from((Ipv6Addr::UNSPECIFIED, 0)),
    }
}

async fn read_replies<C, Req, Resp>(
    socket: Arc<UdpSocket>,
    codec: Arc<C>,
    waiters: Waiters<C::Id, Resp>,
    max_datagram_bytes: usize,
) where
    C: UdpRpcCodec<Req, Resp>,
{
    let mut buffer = vec![0_u8; max_datagram_bytes];
    loop {
        let length = match socket.recv(&mut buffer).await {
            Ok(length) => length,
            Err(error) => {
                tracing::warn!(error = %error, "udp rpc recv failed");
                continue;
            }
        };
        let Some(chunk) = buffer.get(..length) else {
            continue;
        };
        match codec.decode(chunk) {
            Ok((id, response)) => {
                let waiter = waiters.lock().remove(&id);
                if let Some(waiter) = waiter {
                    let _ = waiter.send(response);
                }
            }
            Err(error) => {
                tracing::warn!(error = %error, bytes = length, "udp rpc reply decode failed");
            }
        }
    }
}
