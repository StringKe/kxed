use crate::handle::FabricHandle;
use std::sync::atomic::Ordering;

impl FabricHandle {
    /// 是否把本机纳入放置候选集。默认 false：只有真正装了 Resident runtime 或
    /// 有状态会话 plugin 的进程才应当被 HRW/Pinned 选中。
    #[doc(hidden)]
    pub fn set_resident_hosting(&self, hosting: bool) {
        self.inner
            .resident_hosting
            .store(hosting, Ordering::Release);
    }

    #[doc(hidden)]
    pub fn is_resident_hosting(&self) -> bool {
        self.inner.resident_hosting.load(Ordering::Acquire)
    }

    /// 启动配置里 `fabric.seeds` 非空。N=1 单进程恒为 false。
    #[doc(hidden)]
    pub fn is_clustered(&self) -> bool {
        self.inner.clustered
    }

    /// 本机是否必须按多进程集群处理：`fabric.seeds` 非空，或运行期曾在
    /// membership 投影里观察到远端成员。后半段一旦成立就不再回落，避免
    /// seeds 为空却被别人当 seed 的进程走单进程捷径。
    #[doc(hidden)]
    pub fn is_in_cluster(&self) -> bool {
        self.inner.clustered || self.inner.observed_peers.load(Ordering::Acquire)
    }

    /// `fabric.node_id` 与 `fabric.generation` 是否由配置显式给定。为 false 时
    /// 每次重启都换一个 NodeId，HRW 放置整体重排，实体归属随之全量迁移。
    #[doc(hidden)]
    pub fn has_explicit_identity(&self) -> bool {
        self.inner.explicit_identity
    }

    /// 生效的 `fabric.placement.quorum`。
    #[doc(hidden)]
    pub fn placement_quorum(&self) -> usize {
        self.inner.placement_quorum
    }
}
