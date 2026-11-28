use kxed_core::ProcessTopology;
use kxed_runtime::fabric::FabricHandle;

/// seeds 为空的进程要等别人把它当 seed 加入才进入集群，启动快照看不到这一步，所以跟随 membership epoch 翻转 latch；Fabric shutdown 关闭 epoch 通道后任务自然结束。
pub(crate) fn process_topology(fabric: &FabricHandle) -> ProcessTopology {
    let topology = ProcessTopology::single_process();
    let mut membership = fabric.subscribe_membership();
    if fabric.is_in_cluster() {
        topology.mark_clustered();
        return topology;
    }
    let fabric = fabric.clone();
    let latch = topology.clone();
    tokio::spawn(async move {
        while membership.changed().await.is_ok() {
            if fabric.is_in_cluster() {
                latch.mark_clustered();
                return;
            }
        }
    });
    topology
}
