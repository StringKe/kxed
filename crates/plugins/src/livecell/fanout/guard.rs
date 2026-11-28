//! forward 不会激活时的集群偏差守卫：显式关闭 `livecell.forward.enabled` 或进程不接公开连接，运行期却观察到集群成员时 page token 不带 pinned tag，跨节点访问会静默丢页面。
//! 守卫把这个偏差变成显式错误日志。

use crate::livecell::mesh::LivecellMesh;
use kxed_core::plugin::{PluginResult, PluginRun};
use std::sync::Arc;

pub(crate) fn spawn_cluster_guard(ctx: &PluginRun, mesh: Arc<dyn LivecellMesh>) -> PluginResult {
    let stop = ctx.stop_token();
    ctx.spawn("livecell-cluster-guard", async move {
        let mut membership = mesh.subscribe_membership();
        let mut reported = false;
        loop {
            if !reported && mesh.is_cluster_observed() {
                reported = true;
                tracing::error!(
                    target: "kxed::livecell",
                    live_nodes = mesh.live_owners().len(),
                    "livecell.forward is inactive but this process is in a cluster: page tokens carry no pinned tag and cross-node requests will lose pages; leave livecell.forward.enabled at auto or true on processes that accept public connections"
                );
            }
            tokio::select! {
                _ = stop.cancelled() => return Ok(()),
                changed = membership.changed() => {
                    if changed.is_err() {
                        break;
                    }
                }
            }
        }
        // service task 在 drain 之前返回会让 plugin health 失败。
        stop.cancelled().await;
        Ok(())
    })
}
