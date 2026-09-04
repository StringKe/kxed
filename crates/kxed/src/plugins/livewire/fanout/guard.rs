//! forward 关闭时的集群偏差守卫：forward 只看启动配置 `fabric.seeds`，Resident
//! 看运行期 membership，seeds 为空却被别的节点 gossip 进来时 page token 不带
//! pinned tag，跨节点访问静默丢页面。守卫把这个偏差变成显式错误日志。

use crate::plugin::{PluginResult, PluginStart};
use crate::FabricHandle;

pub(crate) fn spawn_cluster_guard(ctx: &PluginStart, fabric: FabricHandle) -> PluginResult {
    let stop = ctx.stop_token();
    ctx.spawn("livewire-cluster-guard", async move {
        let mut membership = fabric.subscribe_membership();
        let mut reported = false;
        loop {
            if !reported && fabric.in_cluster() {
                reported = true;
                tracing::error!(
                    target: "kxed::livewire",
                    live_nodes = fabric.live_nodes().len(),
                    "livewire.forward is disabled but this process is already in a cluster: page tokens carry no pinned tag and cross-node requests will lose pages; set livewire.forward.enabled=true or configure fabric.seeds"
                );
            }
            tokio::select! {
                _ = stop.cancelled() => return Ok(()),
                changed = membership.changed() => {
                    if changed.is_err() {
                        return Ok(());
                    }
                }
            }
        }
    })
}
