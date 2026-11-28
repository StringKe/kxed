use super::{boot_inner_with_shapes, session_accepting, session_failure_hook, FabricHandle, Inner};
use crate::fabric::config::{FabricConfigError, FabricSettings};
use crate::fabric::session::{PeerHello, PeerSession, SecureStream};
use crate::fabric::types::MailboxHandler;
use crate::fabric::wire_shape::{FabricWireShape, WireShapes};
use std::sync::Arc;

/// warn 里列出的不符 id 上限。
const LOGGED_MISMATCHES: usize = 16;

impl FabricHandle {
    /// 与 `boot_gated` 相同，另在 Hello 里交换本机的 wire 形状表。表超过 `MAX_WIRE_SHAPES`、id 重复或落在 Fabric 控制 kind 上时拒绝启动。
    pub async fn boot_gated_with_wire_shapes<F>(
        config: FabricSettings,
        handler: Arc<dyn MailboxHandler>,
        accepting: F,
        shapes: Vec<FabricWireShape>,
    ) -> Result<Self, FabricConfigError>
    where
        F: Fn() -> bool + Send + Sync + 'static,
    {
        let shapes = WireShapes::new(shapes)?;
        boot_inner_with_shapes(config, handler, true, Arc::new(accepting), shapes).await
    }
}

/// 形状表只做诊断：载荷按字段名编码，形状不同的两端仍能互通，不符项只写 warn 并计入 peers gauge。
pub(super) fn start_session(
    inner: &Arc<Inner>,
    remote: PeerHello,
    remote_shapes: &WireShapes,
    stream: SecureStream,
) -> Arc<PeerSession> {
    let mismatch = inner.wire_shapes.mismatches(remote_shapes);
    if !mismatch.is_empty() {
        tracing::warn!(
            peer = %remote.node,
            count = mismatch.len(),
            ids = ?&mismatch[..mismatch.len().min(LOGGED_MISMATCHES)],
            "Fabric peer declares different wire shapes; payloads still flow and decode by field name, check that both ends run the intended build"
        );
    }
    PeerSession::start(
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
        !mismatch.is_empty(),
    )
}
