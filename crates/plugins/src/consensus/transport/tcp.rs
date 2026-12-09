use crate::consensus::error::ConsensusError;
use crate::consensus::transport::{
    ConsensusRpc, ConsensusRpcResponse, ConsensusTransport, RpcHandler,
};
use crate::consensus::types::NodeId;
use async_trait::async_trait;
use kxed_core::{ExposeSecret, SecretString};
use kxed_runtime::cluster_transport::{
    self, HandshakeProfile, HandshakeRole, PeerStreamPool, PskKey, PskKeyring,
};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;
const CONSENSUS_MAGIC: [u8; 4] = *b"KXCN";
const CONSENSUS_WIRE_VERSION: u8 = 1;
const CONSENSUS_PROLOGUE_CONTEXT: &[u8] = b"kxed-consensus-noise";
const CONSENSUS_PSK_CONTEXT: &str = "kxed-plugin-consensus-noise-psk-v1";

const CONSENSUS_PROFILE: HandshakeProfile = HandshakeProfile::new(
    CONSENSUS_MAGIC,
    CONSENSUS_WIRE_VERSION,
    CONSENSUS_PROLOGUE_CONTEXT,
);

#[derive(Serialize, Deserialize)]
struct WireRequest {
    from: NodeId,
    rpc: ConsensusRpc,
}

/// 基于 `kxed_runtime::cluster_transport` 的私网加密 TCP 共识传输实现。
/// 复用统一 Noise NNpsk0 握手、AES-256-GCM 加密 record 层、长度前缀帧与对等连接池。
pub struct TcpConsensusTransport {
    local_id: NodeId,
    listen_addr: SocketAddr,
    bound_addr: RwLock<Option<SocketAddr>>,
    peers: Arc<RwLock<HashMap<NodeId, SocketAddr>>>,
    keyring: PskKeyring,
    rpc_timeout: Duration,
    pool: PeerStreamPool<NodeId>,
}

impl TcpConsensusTransport {
    pub fn new(
        local_id: NodeId,
        listen_addr: SocketAddr,
        peers: HashMap<NodeId, SocketAddr>,
        psk: &SecretString,
        rpc_timeout: Duration,
    ) -> Result<Self, ConsensusError> {
        if psk.expose_secret().is_empty() {
            return Err(ConsensusError::config(
                "consensus.psk must not be empty for TcpConsensusTransport",
            ));
        }
        let key = PskKey::from_secret(CONSENSUS_PSK_CONTEXT, psk);
        let keyring = PskKeyring::single(key);
        let pool = PeerStreamPool::new(CONSENSUS_PROFILE, keyring.clone(), MAX_FRAME_BYTES);
        Ok(Self {
            local_id,
            listen_addr,
            bound_addr: RwLock::new(None),
            peers: Arc::new(RwLock::new(peers)),
            keyring,
            rpc_timeout,
            pool,
        })
    }

    /// 返回服务端实际绑定的地址（监听端口为 0 时可在启动后读取实际端口）。
    pub fn bound_addr(&self) -> Option<SocketAddr> {
        *self.bound_addr.read()
    }

    /// 动态更新或补充对等节点地址（便于测试按端口 0 绑定后互注地址）。
    pub fn set_peer_addr(&self, node_id: NodeId, addr: SocketAddr) {
        self.peers.write().insert(node_id, addr);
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
        let payload = postcard::to_stdvec(&wire)
            .map_err(|err| ConsensusError::codec(format!("encode tcp rpc request: {err}")))?;

        let resp_bytes = self
            .pool
            .request(target, addr, &payload, self.rpc_timeout)
            .await
            .map_err(|err| {
                ConsensusError::transport(format!("rpc to peer {target} ({addr}): {err}"))
            })?;

        postcard::from_bytes(&resp_bytes)
            .map_err(|err| ConsensusError::codec(format!("decode tcp rpc response: {err}")))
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

        let keyring = self.keyring.clone();
        let peers = Arc::clone(&self.peers);
        let handshake_timeout = self.rpc_timeout;
        let conn_stop = stop.child_token();
        let mut handles = tokio::task::JoinSet::new();

        loop {
            tokio::select! {
                _ = stop.cancelled() => break,
                Some(_) = handles.join_next(), if !handles.is_empty() => {}
                accepted = listener.accept() => {
                    let (stream, peer_addr) = match accepted {
                        Ok(pair) => pair,
                        Err(err) => {
                            tracing::warn!(error = %err, "consensus tcp accept error");
                            continue;
                        }
                    };
                    let handler = Arc::clone(&handler);
                    let keyring = keyring.clone();
                    let peers = Arc::clone(&peers);
                    let token = conn_stop.clone();
                    handles.spawn(async move {
                        handle_connection(
                            stream,
                            peer_addr,
                            handler,
                            keyring,
                            peers,
                            handshake_timeout,
                            token,
                        )
                        .await;
                    });
                }
            }
        }

        conn_stop.cancel();
        let drain_budget = self
            .rpc_timeout
            .clamp(Duration::from_millis(100), Duration::from_secs(5));
        if tokio::time::timeout(drain_budget, async {
            while handles.join_next().await.is_some() {}
        })
        .await
        .is_err()
        {
            handles.abort_all();
            while handles.join_next().await.is_some() {}
        }
        *self.bound_addr.write() = None;
        Ok(())
    }
}

async fn handle_connection(
    stream: TcpStream,
    peer_addr: SocketAddr,
    handler: Arc<dyn RpcHandler>,
    keyring: PskKeyring,
    peers: Arc<RwLock<HashMap<NodeId, SocketAddr>>>,
    rpc_timeout: Duration,
    stop: CancellationToken,
) {
    let known_peer_ip = peers
        .read()
        .values()
        .any(|configured| configured.ip() == peer_addr.ip());
    if !known_peer_ip {
        tracing::warn!(%peer_addr, "consensus tcp connection rejected from unknown peer IP");
        return;
    }

    let mut secure = match tokio::select! {
        _ = stop.cancelled() => return,
        res = tokio::time::timeout(
            rpc_timeout,
            cluster_transport::handshake(stream, &CONSENSUS_PROFILE, &keyring, HandshakeRole::Responder),
        ) => res,
    } {
        Ok(Ok(stream)) => stream,
        Ok(Err(err)) => {
            tracing::debug!(%peer_addr, error = %err, "consensus tcp handshake rejected");
            return;
        }
        Err(_) => {
            tracing::debug!(%peer_addr, "consensus tcp handshake timed out");
            return;
        }
    };

    loop {
        let frame = tokio::select! {
            _ = stop.cancelled() => return,
            res = secure.recv_frame(MAX_FRAME_BYTES) => match res {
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

        let expected_ip = peers.read().get(&wire.from).map(SocketAddr::ip);
        if expected_ip != Some(peer_addr.ip()) {
            tracing::warn!(
                %peer_addr,
                claimed_from = wire.from,
                "consensus tcp request rejected: sender node_id does not match peer IP"
            );
            return;
        }

        let response = match tokio::select! {
            _ = stop.cancelled() => return,
            res = tokio::time::timeout(rpc_timeout, handler.handle_rpc(wire.from, wire.rpc)) => res,
        } {
            Ok(response) => response,
            Err(_) => {
                tracing::warn!(%peer_addr, "consensus tcp handle_rpc timed out");
                return;
            }
        };
        let encoded = match postcard::to_stdvec(&response) {
            Ok(bytes) => bytes,
            Err(err) => {
                tracing::warn!(%peer_addr, error = %err, "failed to encode consensus tcp response");
                return;
            }
        };
        match tokio::select! {
            _ = stop.cancelled() => return,
            res = tokio::time::timeout(rpc_timeout, secure.send_frame(&encoded, MAX_FRAME_BYTES)) => res,
        } {
            Ok(Ok(())) => {}
            Ok(Err(err)) => {
                tracing::debug!(%peer_addr, error = %err, "failed to write consensus tcp response");
                return;
            }
            Err(_) => {
                tracing::debug!(%peer_addr, "consensus tcp send_frame timed out");
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::consensus::transport::TimeoutNowReq;
    use tokio::sync::Notify;

    struct BlockingHandler {
        entered: Arc<Notify>,
    }

    #[async_trait]
    impl RpcHandler for BlockingHandler {
        async fn handle_rpc(&self, _from: NodeId, _rpc: ConsensusRpc) -> ConsensusRpcResponse {
            self.entered.notify_one();
            std::future::pending::<ConsensusRpcResponse>().await
        }
    }

    #[tokio::test]
    async fn serve_exits_promptly_when_stopped_during_blocked_rpc() {
        let psk = SecretString::from("test-consensus-psk");
        let mut server_peers = HashMap::new();
        server_peers.insert(2, "127.0.0.1:0".parse().unwrap());
        let server = Arc::new(
            TcpConsensusTransport::new(
                1,
                "127.0.0.1:0".parse().unwrap(),
                server_peers,
                &psk,
                Duration::from_secs(10),
            )
            .unwrap(),
        );
        let entered = Arc::new(Notify::new());
        let handler: Arc<dyn RpcHandler> = Arc::new(BlockingHandler {
            entered: Arc::clone(&entered),
        });
        let stop = CancellationToken::new();

        let server_task = {
            let server = Arc::clone(&server);
            let stop = stop.clone();
            tokio::spawn(async move { server.serve(handler, stop).await })
        };

        let bound = loop {
            if let Some(addr) = server.bound_addr() {
                break addr;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        };

        let mut peers = HashMap::new();
        peers.insert(1, bound);
        let client = Arc::new(
            TcpConsensusTransport::new(
                2,
                "127.0.0.1:0".parse().unwrap(),
                peers,
                &psk,
                Duration::from_secs(5),
            )
            .unwrap(),
        );

        let client_task = {
            let client = Arc::clone(&client);
            tokio::spawn(async move {
                client
                    .send_rpc(
                        1,
                        ConsensusRpc::TimeoutNow(TimeoutNowReq {
                            term: 1,
                            leader_id: 2,
                        }),
                    )
                    .await
            })
        };

        tokio::time::timeout(Duration::from_secs(2), entered.notified())
            .await
            .expect("server should enter handle_rpc");

        stop.cancel();
        let serve_res = tokio::time::timeout(Duration::from_secs(1), server_task)
            .await
            .expect("serve() must not hang when stop is cancelled during blocked handle_rpc")
            .unwrap();
        assert!(serve_res.is_ok());

        let _ = tokio::time::timeout(Duration::from_secs(1), client_task).await;
    }
}
