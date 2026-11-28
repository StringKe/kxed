use crate::consensus::error::ConsensusError;
use crate::consensus::transport::{
    ConsensusRpc, ConsensusRpcResponse, ConsensusTransport, RpcHandler,
};
use crate::consensus::types::NodeId;
use async_trait::async_trait;
use kxed_core::{ExposeSecret, SecretString};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use subtle::ConstantTimeEq;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;
const AUTH_TAG_LEN: usize = 32;
const PSK_CONTEXT: &str = "kxed-plugin-consensus-tcp-psk-v1";

#[derive(Serialize, Deserialize)]
struct WireRequest {
    from: NodeId,
    rpc: ConsensusRpc,
}

/// 独立私网 TCP 共识传输实现。
/// 采用长度前缀 + 可选 PSK（blake3 MAC）+ `postcard` 二进制帧，支持连接复用、断线重连与大快照分片。
pub struct TcpConsensusTransport {
    local_id: NodeId,
    listen_addr: SocketAddr,
    bound_addr: RwLock<Option<SocketAddr>>,
    peers: RwLock<HashMap<NodeId, SocketAddr>>,
    psk_key: Option<[u8; 32]>,
    rpc_timeout: Duration,
    connections: Mutex<HashMap<NodeId, Arc<Mutex<Option<TcpStream>>>>>,
}

impl TcpConsensusTransport {
    pub fn new(
        local_id: NodeId,
        listen_addr: SocketAddr,
        peers: HashMap<NodeId, SocketAddr>,
        psk: Option<&SecretString>,
        rpc_timeout: Duration,
    ) -> Self {
        let psk_key =
            psk.map(|secret| blake3::derive_key(PSK_CONTEXT, secret.expose_secret().as_bytes()));
        Self {
            local_id,
            listen_addr,
            bound_addr: RwLock::new(None),
            peers: RwLock::new(peers),
            psk_key,
            rpc_timeout,
            connections: Mutex::new(HashMap::new()),
        }
    }

    /// 返回服务端实际绑定的地址（监听端口为 0 时可在启动后读取实际端口）。
    pub fn bound_addr(&self) -> Option<SocketAddr> {
        *self.bound_addr.read()
    }

    /// 动态更新或补充对等节点地址（便于测试按端口 0 绑定后互注地址）。
    pub fn set_peer_addr(&self, node_id: NodeId, addr: SocketAddr) {
        self.peers.write().insert(node_id, addr);
    }

    async fn peer_slot(&self, target: NodeId) -> Arc<Mutex<Option<TcpStream>>> {
        let mut map = self.connections.lock().await;
        map.entry(target)
            .or_insert_with(|| Arc::new(Mutex::new(None)))
            .clone()
    }

    async fn send_once(
        &self,
        stream: &mut TcpStream,
        request: &WireRequest,
    ) -> Result<ConsensusRpcResponse, ConsensusError> {
        let payload = postcard::to_stdvec(request)
            .map_err(|err| ConsensusError::codec(format!("encode tcp rpc request: {err}")))?;
        write_frame(stream, &payload, self.psk_key.as_ref()).await?;
        let resp_bytes = read_frame(stream, self.psk_key.as_ref()).await?;
        postcard::from_bytes(&resp_bytes)
            .map_err(|err| ConsensusError::codec(format!("decode tcp rpc response: {err}")))
    }
}

#[async_trait]
impl ConsensusTransport for TcpConsensusTransport {
    async fn send_rpc(
        &self,
        target: NodeId,
        request: ConsensusRpc,
    ) -> Result<ConsensusRpcResponse, ConsensusError> {
        let addr =
            self.peers.read().get(&target).copied().ok_or_else(|| {
                ConsensusError::transport(format!("unknown peer node_id {target}"))
            })?;

        let wire = WireRequest {
            from: self.local_id,
            rpc: request,
        };
        let slot = self.peer_slot(target).await;

        let fut = async {
            let mut guard = slot.lock().await;
            if let Some(stream) = guard.as_mut() {
                match self.send_once(stream, &wire).await {
                    Ok(resp) => return Ok(resp),
                    Err(_) => {
                        *guard = None;
                    }
                }
            }

            let mut stream = TcpStream::connect(addr).await.map_err(|err| {
                ConsensusError::transport(format!("connect peer {target} ({addr}): {err}"))
            })?;
            let _ = stream.set_nodelay(true);
            let result = self.send_once(&mut stream, &wire).await;
            if result.is_ok() {
                *guard = Some(stream);
            }
            result
        };

        tokio::time::timeout(self.rpc_timeout, fut)
            .await
            .map_err(|_| ConsensusError::transport(format!("rpc to peer {target} timed out")))?
    }

    async fn serve(
        &self,
        handler: Arc<dyn RpcHandler>,
        stop: CancellationToken,
    ) -> Result<(), ConsensusError> {
        let listener = TcpListener::bind(self.listen_addr).await.map_err(|err| {
            ConsensusError::transport(format!("bind consensus tcp {}: {err}", self.listen_addr))
        })?;
        let local_addr = listener
            .local_addr()
            .map_err(|err| ConsensusError::transport(format!("read bound tcp addr: {err}")))?;
        *self.bound_addr.write() = Some(local_addr);
        tracing::info!(node_id = self.local_id, %local_addr, "consensus tcp transport listening");

        let psk_key = self.psk_key;
        let conn_stop = stop.child_token();
        let mut handles = tokio::task::JoinSet::new();

        loop {
            tokio::select! {
                _ = stop.cancelled() => break,
                Some(_) = handles.join_next(), if !handles.is_empty() => {}
                accepted = listener.accept() => {
                    let (mut stream, peer_addr) = match accepted {
                        Ok(pair) => pair,
                        Err(err) => {
                            tracing::warn!(error = %err, "consensus tcp accept error");
                            continue;
                        }
                    };
                    let _ = stream.set_nodelay(true);
                    let handler = Arc::clone(&handler);
                    let token = conn_stop.clone();
                    handles.spawn(async move {
                        handle_connection(&mut stream, peer_addr, handler, psk_key, token).await;
                    });
                }
            }
        }

        conn_stop.cancel();
        while handles.join_next().await.is_some() {}
        *self.bound_addr.write() = None;
        Ok(())
    }
}

async fn handle_connection(
    stream: &mut TcpStream,
    peer_addr: SocketAddr,
    handler: Arc<dyn RpcHandler>,
    psk_key: Option<[u8; 32]>,
    stop: CancellationToken,
) {
    loop {
        let frame = tokio::select! {
            _ = stop.cancelled() => return,
            res = read_frame(stream, psk_key.as_ref()) => match res {
                Ok(bytes) => bytes,
                Err(err) => {
                    tracing::debug!(%peer_addr, error = %err, "consensus tcp peer connection closed");
                    return;
                }
            }
        };

        let wire: WireRequest = match postcard::from_bytes(&frame) {
            Ok(req) => req,
            Err(err) => {
                tracing::warn!(%peer_addr, error = %err, "invalid consensus tcp request frame");
                return;
            }
        };

        let response = handler.handle_rpc(wire.from, wire.rpc).await;
        let encoded = match postcard::to_stdvec(&response) {
            Ok(bytes) => bytes,
            Err(err) => {
                tracing::warn!(%peer_addr, error = %err, "failed to encode consensus tcp response");
                return;
            }
        };
        if let Err(err) = write_frame(stream, &encoded, psk_key.as_ref()).await {
            tracing::debug!(%peer_addr, error = %err, "failed to write consensus tcp response");
            return;
        }
    }
}

fn compute_auth_tag(payload: &[u8], psk_key: Option<&[u8; 32]>) -> [u8; AUTH_TAG_LEN] {
    match psk_key {
        Some(key) => *blake3::keyed_hash(key, payload).as_bytes(),
        None => [0u8; AUTH_TAG_LEN],
    }
}

async fn write_frame(
    stream: &mut TcpStream,
    payload: &[u8],
    psk_key: Option<&[u8; 32]>,
) -> Result<(), ConsensusError> {
    if payload.len() > MAX_FRAME_BYTES {
        return Err(ConsensusError::transport(format!(
            "tcp frame size {} exceeds max {}",
            payload.len(),
            MAX_FRAME_BYTES
        )));
    }
    let len_bytes = (payload.len() as u32).to_be_bytes();
    let tag = compute_auth_tag(payload, psk_key);
    stream
        .write_all(&len_bytes)
        .await
        .map_err(|err| ConsensusError::transport(format!("tcp write len: {err}")))?;
    stream
        .write_all(&tag)
        .await
        .map_err(|err| ConsensusError::transport(format!("tcp write auth tag: {err}")))?;
    stream
        .write_all(payload)
        .await
        .map_err(|err| ConsensusError::transport(format!("tcp write payload: {err}")))?;
    Ok(())
}

async fn read_frame(
    stream: &mut TcpStream,
    psk_key: Option<&[u8; 32]>,
) -> Result<Vec<u8>, ConsensusError> {
    let mut len_buf = [0u8; 4];
    stream
        .read_exact(&mut len_buf)
        .await
        .map_err(|err| ConsensusError::transport(format!("tcp read len: {err}")))?;
    let len = u32::from_be_bytes(len_buf) as usize;
    if len > MAX_FRAME_BYTES {
        return Err(ConsensusError::transport(format!(
            "incoming tcp frame size {len} exceeds max {MAX_FRAME_BYTES}"
        )));
    }
    let mut received_tag = [0u8; AUTH_TAG_LEN];
    stream
        .read_exact(&mut received_tag)
        .await
        .map_err(|err| ConsensusError::transport(format!("tcp read auth tag: {err}")))?;
    let mut payload = vec![0u8; len];
    stream
        .read_exact(&mut payload)
        .await
        .map_err(|err| ConsensusError::transport(format!("tcp read payload: {err}")))?;

    if psk_key.is_some() {
        let expected_tag = compute_auth_tag(&payload, psk_key);
        if !bool::from(expected_tag.ct_eq(&received_tag)) {
            return Err(ConsensusError::transport(
                "consensus tcp psk authentication failed",
            ));
        }
    }
    Ok(payload)
}
