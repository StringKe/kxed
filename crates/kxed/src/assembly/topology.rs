use crate::plugin::{PluginError, PluginResult};
use kxed_core::{ConfigRepository, ProcessRole, ProcessTopology};
use kxed_runtime::fabric::FabricHandle;

/// 生产环境以 `server.role = "all"` 且未启用 Fabric 组网运行时，要求显式声明 `server.multi_process`（`true` 或 `false`），
/// 防止多份 `all` 漏配导致进程内数据面守卫静默退回单机默认。开发与测试环境保留默认单机行为，拆分角色与 Fabric 组网已自带多进程语义。
pub(crate) fn check_production_multi_process(
    repository: &ConfigRepository,
    role: ProcessRole,
    starts_clustered: bool,
) -> PluginResult {
    if role != ProcessRole::All
        || starts_clustered
        || !is_production_environment(repository.environment())
    {
        return Ok(());
    }
    if repository.contains("server.multi_process")? {
        return Ok(());
    }
    Err(PluginError::config(format!(
        "server.multi_process must be explicitly set to true or false in environment \"{}\" when server.role = \"all\" without Fabric clustering: set server.multi_process = true (or KXED__SERVER__MULTI_PROCESS=true) when running multiple instances behind a load balancer, or server.multi_process = false (or KXED__SERVER__MULTI_PROCESS=false) for a single-instance deployment",
        repository.environment()
    )))
}

fn is_production_environment(environment: &str) -> bool {
    matches!(
        environment.to_ascii_lowercase().as_str(),
        "production" | "prod"
    )
}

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
