use kxed_core::ProcessTopology;
use kxed_runtime::fabric::FabricHandle;

/// 按静态启动配置构造进程拓扑，供 `config check` 与启动期共用同一口径：
/// Fabric 集群配置触发 `cluster()`，`server.multi_process` 或拆分角色（`web`/`worker`）触发 `mark_multi_process()`。
pub(crate) fn configured_process_topology(
    starts_clustered: bool,
    multi_process: bool,
) -> ProcessTopology {
    let topology = if starts_clustered {
        ProcessTopology::cluster()
    } else {
        ProcessTopology::single_process()
    };
    if multi_process {
        topology.mark_multi_process();
    }
    topology
}

/// seeds 为空的进程要等别人把它当 seed 加入才进入集群，启动快照看不到这一步，所以跟随 membership epoch 翻转 latch；Fabric shutdown 关闭 epoch 通道后任务自然结束。
/// 非 Fabric 集群但开启 `server.multi_process` 或拆分 `web`/`worker` 角色时，在启动期即锁存 `multi_process`。
pub(crate) fn process_topology(fabric: &FabricHandle, multi_process: bool) -> ProcessTopology {
    let topology = ProcessTopology::single_process();
    if multi_process {
        topology.mark_multi_process();
    }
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
