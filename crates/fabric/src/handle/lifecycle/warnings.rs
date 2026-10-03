use crate::config::FabricConfig;
use crate::handle::Inner;

const PSK_MISSING: &str = "fabric.psk is not set; any process that can reach the Fabric TCP and gossip ports can join this mesh";

/// 有 seeds 的进程在启动时就知道自己处在多节点部署里。Fabric 帧本身不加密也不做完整性保护，
/// advertise 落在公网地址等于把 mesh 暴露给整个互联网。
pub(in crate::handle) fn warn_boot_exposure(config: &FabricConfig) {
    if config.psk.is_none() && !config.seeds.is_empty() {
        tracing::warn!("{}", PSK_MISSING);
    }
    for (endpoint, addr) in config.public_endpoints() {
        tracing::warn!(
            endpoint,
            %addr,
            "Fabric {endpoint} uses a public address; Fabric frames are neither encrypted nor integrity-protected, keep the mesh on a private network or a tunnel"
        );
    }
}

/// seeds 为空的进程被别人当作 seed 拉进集群时，启动期的告警条件都不成立，
/// 只能在第一次观察到远端成员时补报；`observed_peers` 只翻转一次，所以每进程至多一条。
pub(in crate::handle) fn warn_passive_join(inner: &Inner) {
    if inner.clustered {
        return;
    }
    if inner.auth_key.is_none() {
        tracing::warn!("{}", PSK_MISSING);
    }
    if inner.placement_quorum < 2 {
        tracing::warn!(
            quorum = inner.placement_quorum,
            "this seedless process joined a Fabric cluster with fabric.placement.quorum = 1; when isolated it still treats itself as the Resident and Cron owner, configure fabric.seeds and a majority quorum"
        );
    }
}
