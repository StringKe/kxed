//! livecell plugin 的跨进程接线。plugin 只认识 `LivecellMesh` SPI，真实投递由 facade 在这里用 Fabric 实现并反向注入；没有它 N>1 会静默退化成单进程路径。

use crate::plugins::livecell::mesh::{
    InstalledLivecellMesh, LivecellMesh, MeshAskError, MeshAskFuture, MeshHandlerError,
    MeshInbound, MeshReply, OwnerId, PinnedTag, MAX_MESH_HEADER, MAX_MESH_PAYLOAD, MESH_WIRE_KIND,
};
use bytes::Bytes;
use kxed_core::Reject;
use kxed_runtime::fabric::{
    AskError, AskHandlerError, Dest, EnvelopeParts, FabricHandle, NodeId, ProcessCapabilities,
    ReplyParts,
};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;

#[cfg(test)]
mod tests;

/// plugin 声明的槽位与两个容量分属两个 crate，这里把它们绑在编译期。plugin 侧的 fail-closed 校验只有在容量与传输层逐字相等时才既不放行超帧也不误拒合法帧。
pub(crate) const SESSION_KIND: u16 = MESH_WIRE_KIND;
const _: () = assert!(SESSION_KIND == kxed_runtime::fabric::KIND_PLUGIN_SESSION);
const _: () = assert!(MAX_MESH_PAYLOAD == kxed_runtime::fabric::MAX_PAYLOAD);
const _: () = assert!(MAX_MESH_HEADER == kxed_runtime::fabric::MAX_METADATA);

/// facade 私有实现：把 plugin 的 `OwnerId` 与 Fabric 的 `NodeId` 直接换算，plugin 因此拿不到也不需要 `NodeId`。
struct FabricLivecellMesh {
    fabric: FabricHandle,
}

/// 注入位的构造入口：在 plugin 注册之前放进 framework state，`LivecellPlugin::build` 读到它就走真实 mesh，读不到才回落单进程实现。
pub(crate) fn installed_livecell_mesh(fabric: FabricHandle) -> InstalledLivecellMesh {
    InstalledLivecellMesh::new(Arc::new(FabricLivecellMesh { fabric }))
}

const fn owner_of(node: NodeId) -> OwnerId {
    OwnerId::new(node.0)
}

const fn node_of(owner: OwnerId) -> NodeId {
    NodeId(owner.into_raw())
}

impl LivecellMesh for FabricLivecellMesh {
    fn local_owner(&self) -> OwnerId {
        owner_of(self.fabric.local_id())
    }

    fn local_pinned_tag(&self) -> PinnedTag {
        kxed_runtime::fabric::placement::pinned_tag(
            self.fabric.local_id(),
            self.fabric.local_generation(),
        )
    }

    fn live_owners(&self) -> Vec<OwnerId> {
        self.fabric.live_nodes().into_iter().map(owner_of).collect()
    }

    fn live_owner_tags(&self) -> Vec<(PinnedTag, OwnerId)> {
        self.fabric
            .live_node_generations()
            .into_iter()
            .map(|(node, generation)| {
                (
                    kxed_runtime::fabric::placement::pinned_tag(node, generation),
                    owner_of(node),
                )
            })
            .collect()
    }

    fn subscribe_membership(&self) -> watch::Receiver<u64> {
        self.fabric.subscribe_membership()
    }

    fn is_cluster_configured(&self) -> bool {
        self.fabric.is_clustered()
    }

    fn is_cluster_observed(&self) -> bool {
        self.fabric.is_in_cluster()
    }

    fn accepts_public_connections(&self) -> bool {
        self.fabric
            .capabilities()
            .contains(ProcessCapabilities::PUBLIC_CONNECTIONS)
    }

    fn tell(&self, target: OwnerId, header: Bytes, payload: Bytes) -> Result<(), Reject> {
        self.fabric
            .tell_segmented(Dest::Node(node_of(target)), SESSION_KIND, header, payload)
    }

    fn ask(
        &self,
        target: OwnerId,
        header: Bytes,
        payload: Bytes,
        timeout: Duration,
    ) -> MeshAskFuture {
        let fabric = self.fabric.clone();
        Box::pin(async move {
            let parts = fabric
                .ask_segmented(
                    Dest::Node(node_of(target)),
                    SESSION_KIND,
                    header,
                    payload,
                    timeout,
                )
                .await
                .map_err(ask_error)?;
            let (metadata, payload) = parts.into_parts();
            MeshReply::new(metadata, payload).map_err(|_| MeshAskError::TooLarge)
        })
    }
}

/// handler 报错在这里和限流、过载一起收成 `Busy`：接入进程对这一类只记 metric 并回 503，不自动重投，owner 的内部错误因此既不改变分流也不穿到浏览器。
fn ask_error(error: AskError) -> MeshAskError {
    match error {
        AskError::Busy | AskError::Overloaded | AskError::Handler(_) => MeshAskError::Busy,
        AskError::Timeout => MeshAskError::Timeout,
        AskError::PeerDead => MeshAskError::PeerDead,
        AskError::Closed => MeshAskError::Closed,
        AskError::NoRoute => MeshAskError::NoRoute,
        AskError::TooLarge => MeshAskError::TooLarge,
        AskError::Interrupted => MeshAskError::Interrupted,
    }
}

/// 入站帧的唯一换算点：路由头走 metadata 段，`source` 由传输层填写，plugin 据此判定 attachment 的来源可信。
pub(crate) fn mesh_inbound(parts: EnvelopeParts) -> MeshInbound {
    let source = parts.envelope().source.map(owner_of);
    let (envelope, metadata) = parts.into_parts();
    MeshInbound::new(source, metadata, envelope.payload)
}

/// owner 侧应答的唯一换算点。`Handler` 携带的是已脱敏文案，原样交给传输层回传给接入进程。
pub(crate) fn reply_parts(
    reply: Result<MeshReply, MeshHandlerError>,
) -> Result<ReplyParts, AskHandlerError> {
    match reply {
        Ok(reply) => {
            let (metadata, payload) = reply.into_parts();
            ReplyParts::segmented(metadata, payload)
        }
        Err(MeshHandlerError::Handler(message)) => Err(AskHandlerError::Handler(message)),
        Err(MeshHandlerError::TooLarge) => Err(AskHandlerError::TooLarge),
    }
}
