use super::{boot_inner_with_shapes, session_accepting, session_failure_hook, FabricHandle, Inner};
use crate::config::{ConfigError, FabricConfig};
use crate::session::{PeerHello, Session};
use crate::types::{MailboxHandler, NodeId};
use crate::wire_shape::{WireShape, WireShapes};
use std::sync::Arc;
use tokio::net::TcpStream;

/// warn 里列出的不符 id 上限，完整集合由 `peer_wire_shape_matches` 逐项查询。
const LOGGED_MISMATCHES: usize = 16;

impl FabricHandle {
    /// 与 `boot_gated` 相同，另在 Hello 里交换本机的 wire 形状表。表超过 `MAX_WIRE_SHAPES`、
    /// id 重复或落在 Fabric 控制 kind 上时拒绝启动。
    pub async fn boot_gated_with_wire_shapes<F>(
        config: FabricConfig,
        handler: Arc<dyn MailboxHandler>,
        accepting: F,
        shapes: Vec<WireShape>,
    ) -> Result<Self, ConfigError>
    where
        F: Fn() -> bool + Send + Sync + 'static,
    {
        let shapes = WireShapes::new(shapes)?;
        boot_inner_with_shapes(config, handler, true, Arc::new(accepting), shapes).await
    }

    /// 本机与 `peer` 当前 session 对 `id` 的形状是否一致。任一端未声明该 id、或尚无 session 时
    /// 返回 true；宿主命名空间的 id 只能靠调用方据此跳过不符的执行者。
    pub fn peer_wire_shape_matches(&self, peer: NodeId, id: u64) -> bool {
        self.inner
            .sessions
            .lock()
            .get(&peer)
            .is_none_or(|session| !session.shape_mismatched(id))
    }
}

/// 握手完成后由两端形状表求出不符项再启动 session，入站检查从第一帧起就生效。
pub(super) fn start_session(
    inner: &Arc<Inner>,
    remote: PeerHello,
    remote_shapes: &WireShapes,
    stream: TcpStream,
) -> Arc<Session> {
    let mismatch = inner.wire_shapes.mismatches(remote_shapes);
    if !mismatch.is_empty() {
        tracing::warn!(
            peer = %remote.node,
            count = mismatch.len(),
            ids = ?&mismatch[..mismatch.len().min(LOGGED_MISMATCHES)],
            "Fabric peer declares different wire shapes; these kinds are refused with NoRoute until both ends run the same build"
        );
    }
    Session::start(
        remote,
        stream,
        inner.handler.clone(),
        session_accepting(inner),
        inner.inbound.clone(),
        inner.asks.clone(),
        inner.acks.clone(),
        inner.metrics.clone(),
        inner.ask_handlers.clone(),
        session_failure_hook(inner),
        mismatch,
    )
}
