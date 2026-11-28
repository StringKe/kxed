use crate::fabric::handle::Inner;

/// 只能在第一次观察到远端成员时补报；`observed_peers` 只翻转一次，所以每进程每类至多一条。
pub(in crate::fabric::handle) fn warn_first_peer(inner: &Inner) {
    warn_loopback_key(inner);
    warn_passive_join(inner);
}

/// 单进程从不触发；一旦组网就说明本机回环上的其他进程同样能用这把公开 key 入网。
fn warn_loopback_key(inner: &Inner) {
    if inner.fabric_keys.is_loopback_default() {
        tracing::warn!(
            "this Fabric process formed a cluster with the built-in loopback key derived from a public constant; any process that can reach loopback on this host can join the mesh, configure fabric.psk on shared hosts and in multi-container Pods"
        );
    }
}

/// seeds 为空的进程被别人当作 seed 拉进集群时，启动期的 quorum 校验不成立。
fn warn_passive_join(inner: &Inner) {
    if inner.clustered {
        return;
    }
    if inner.placement_quorum < 2 {
        tracing::warn!(
            quorum = inner.placement_quorum,
            "this seedless process joined a Fabric cluster with fabric.placement.quorum = 1; when isolated it still treats itself as the Resident and Cron owner, configure fabric.seeds and a majority quorum"
        );
    }
}
