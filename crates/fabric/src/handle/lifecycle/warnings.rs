use crate::handle::Inner;

/// seeds 为空的进程被别人当作 seed 拉进集群时，启动期的 quorum 校验不成立，
/// 只能在第一次观察到远端成员时补报；`observed_peers` 只翻转一次，所以每进程至多一条。
pub(in crate::handle) fn warn_passive_join(inner: &Inner) {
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
