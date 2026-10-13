//! `LivecellRuntime::publish` 的集群扇出：只转发消息，HTML 在每个节点按本地 page 的 viewer 渲染，
//! 不跨节点搬运按某个 viewer 渲染出的内容。tell 尽力而为，不 ack、不重传，与 effect relay 同口径计入
//! `kxed_livecell_relay_total{target="topic"}`。

use super::{LcHeader, LcOp, LcRelayBody, LivecellForward};
use crate::mesh::LivecellMesh;
use crate::metrics::LivecellMetrics;
use bytes::Bytes;
use kxed_livecell::{TopicMessage, Viewer};
use std::sync::Arc;

/// 注入 `ClusterRelay::with_publish` 的闭包。只持有 mesh 与 metrics：runtime 持有这个闭包，
/// 闭包再持有转发器会让 runtime 与转发器互相引用。
pub(crate) fn publish_relay(
    mesh: Arc<dyn LivecellMesh>,
    metrics: Arc<LivecellMetrics>,
    epoch: [u8; 8],
) -> impl Fn(&TopicMessage) + Send + Sync + 'static {
    move |message: &TopicMessage| {
        let local = mesh.local_owner();
        let peers: Vec<_> = mesh
            .live_owners()
            .into_iter()
            .filter(|owner| *owner != local)
            .collect();
        if peers.is_empty() {
            return;
        }
        let header = LcHeader::from_viewer(epoch, LcOp::Relay, &Viewer::anonymous());
        let encoded = header.encode().ok().zip(
            serde_json::to_vec(&LcRelayBody::Publish(message.clone()))
                .ok()
                .map(Bytes::from),
        );
        let Some((metadata, body)) = encoded else {
            for _ in &peers {
                metrics.record_relay("topic", "rejected");
            }
            return;
        };
        for peer in peers {
            let outcome = match mesh.tell(peer, metadata.clone(), body.clone()) {
                Ok(()) => "sent",
                Err(_) => "rejected",
            };
            metrics.record_relay("topic", outcome);
        }
    }
}

/// 入站：来源已由调用方核验为存活成员；只在本机分发，不再扇出。
pub(crate) fn deliver_publish(forward: &LivecellForward, message: TopicMessage) {
    let outcome = match forward.runtime().publish_relayed(message) {
        Ok(_) => "delivered",
        Err(error) => {
            if let Some(suppressed) = forward.relay_warnings().admit() {
                tracing::warn!(target: "kxed::livecell", error = %error, suppressed, "livecell relayed topic message rejected");
            }
            "rejected"
        }
    };
    forward.metrics().record_relay("topic", outcome);
}
