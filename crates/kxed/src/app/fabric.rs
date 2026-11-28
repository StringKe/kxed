use super::builder::set_once;
use super::App;
use std::sync::Arc;

const FABRIC_MEMBERSHIP_SLOT: &str = "fabric_membership";

impl App {
    /// 注入自定义 Fabric 第 1 层对端发现源（可多次调用叠加多个发现源）。
    pub fn fabric_discovery(
        mut self,
        discovery: Arc<dyn kxed_runtime::fabric::PeerDiscovery>,
    ) -> Self {
        self.fabric_discoveries.push(discovery);
        self
    }

    /// 显式注入自定义 Fabric 第 2 层成员面后端，替代 `fabric.membership_backend` 构造的默认后端；与 `fabric_membership_with_termination` 共用一个槽位，重复调用时 `start` 失败。
    pub fn fabric_membership(
        mut self,
        membership: Arc<dyn kxed_runtime::fabric::MembershipBackend>,
    ) -> Self {
        set_once(
            &mut self.fabric_membership,
            (membership, None),
            FABRIC_MEMBERSHIP_SLOT,
            &mut self.startup_errors,
        );
        self
    }

    /// 显式注入自定义 Fabric 第 2 层成员面后端及其后台终止监控 future；与 `fabric_membership` 共用一个槽位，重复调用时 `start` 失败。
    pub fn fabric_membership_with_termination(
        mut self,
        membership: Arc<dyn kxed_runtime::fabric::MembershipBackend>,
        termination: kxed_runtime::fabric::MembershipTermination,
    ) -> Self {
        set_once(
            &mut self.fabric_membership,
            (membership, Some(termination)),
            FABRIC_MEMBERSHIP_SLOT,
            &mut self.startup_errors,
        );
        self
    }
}
