use super::*;
use crate::consensus::transport::TimeoutNowReq;
use kxed_core::testing::EVENT_LIMIT;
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

    tokio::time::timeout(EVENT_LIMIT, entered.notified())
        .await
        .expect("server should enter handle_rpc");

    stop.cancel();
    let serve_res = tokio::time::timeout(EVENT_LIMIT, server_task)
        .await
        .expect("serve() must not hang when stop is cancelled during blocked handle_rpc")
        .unwrap();
    assert!(serve_res.is_ok());

    let _ = tokio::time::timeout(EVENT_LIMIT, client_task).await;
}
