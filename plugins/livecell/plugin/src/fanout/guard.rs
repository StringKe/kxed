//! forward 关闭时的集群偏差守卫：forward 只看启动配置 `fabric.seeds`，Resident
//! 看运行期 membership，seeds 为空却被别的节点 gossip 进来时 page token 不带
//! pinned tag，跨节点访问静默丢页面。守卫把这个偏差变成显式错误日志。

use crate::mesh::LivecellMesh;
use kxed_core::plugin::{PluginResult, PluginStart};
use std::sync::Arc;

pub(crate) fn spawn_cluster_guard(ctx: &PluginStart, mesh: Arc<dyn LivecellMesh>) -> PluginResult {
    let stop = ctx.stop_token();
    ctx.spawn("livecell-cluster-guard", async move {
        let mut membership = mesh.subscribe_membership();
        let mut reported = false;
        loop {
            if !reported && mesh.cluster_observed() {
                reported = true;
                tracing::error!(
                    target: "kxed::livecell",
                    live_nodes = mesh.live_owners().len(),
                    "livecell.forward is disabled but this process is already in a cluster: page tokens carry no pinned tag and cross-node requests will lose pages; set livecell.forward.enabled=true or configure fabric.seeds"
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
