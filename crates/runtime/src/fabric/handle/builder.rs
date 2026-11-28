use super::lifecycle::{boot_with_options, BootOptions};
use super::{AcceptingCheck, FabricHandle};
use crate::fabric::config::{FabricConfigError, FabricSettings};
use crate::fabric::discovery::PeerDiscovery;
use crate::fabric::membership::{MembershipBackend, MembershipTermination};
use crate::fabric::types::MailboxHandler;
use crate::fabric::wire_shape::{FabricWireShape, WireShapes};
use std::sync::Arc;

/// `FabricHandle` 构建器：支持在启动前注入自定义第 1 层 `PeerDiscovery` 与第 2 层 `MembershipBackend`。
pub struct FabricBuilder {
    config: FabricSettings,
    handler: Arc<dyn MailboxHandler>,
    accepting: AcceptingCheck,
    wire_shapes: Vec<FabricWireShape>,
    discoveries: Vec<Arc<dyn PeerDiscovery>>,
    membership: Option<Arc<dyn MembershipBackend>>,
    membership_termination: Option<MembershipTermination>,
}

impl FabricBuilder {
    pub fn new(config: FabricSettings, handler: Arc<dyn MailboxHandler>) -> Self {
        Self {
            config,
            handler,
            accepting: Arc::new(|| true),
            wire_shapes: Vec::new(),
            discoveries: Vec::new(),
            membership: None,
            membership_termination: None,
        }
    }

    pub fn accepting<F>(mut self, accepting: F) -> Self
    where
        F: Fn() -> bool + Send + Sync + 'static,
    {
        self.accepting = Arc::new(accepting);
        self
    }

    pub fn wire_shapes(mut self, shapes: Vec<FabricWireShape>) -> Self {
        self.wire_shapes = shapes;
        self
    }

    /// 注入自定义第 1 层对端发现器（可多次调用叠加多个发现源）。
    pub fn with_discovery<D: PeerDiscovery>(mut self, discovery: D) -> Self {
        self.discoveries.push(Arc::new(discovery));
        self
    }

    /// 以 `Arc` 形式注入自定义第 1 层对端发现器。
    pub fn with_discovery_arc(mut self, discovery: Arc<dyn PeerDiscovery>) -> Self {
        self.discoveries.push(discovery);
        self
    }

    /// 注入自定义第 2 层成员面后端，替代配置默认的 `chitchat` / `static` 后端。
    pub fn with_membership<M: MembershipBackend>(mut self, membership: M) -> Self {
        self.membership = Some(Arc::new(membership));
        self.membership_termination = None;
        self
    }

    /// 以 `Arc` 形式注入自定义第 2 层成员面后端。
    pub fn with_membership_arc(mut self, membership: Arc<dyn MembershipBackend>) -> Self {
        self.membership = Some(membership);
        self.membership_termination = None;
        self
    }

    /// 注入自定义第 2 层成员面后端及其生命周期终止监控 future。
    pub fn with_membership_and_termination(
        mut self,
        membership: Arc<dyn MembershipBackend>,
        termination: MembershipTermination,
    ) -> Self {
        self.membership = Some(membership);
        self.membership_termination = Some(termination);
        self
    }

    pub async fn boot(self) -> Result<FabricHandle, FabricConfigError> {
        let wire_shapes = WireShapes::new(self.wire_shapes)?;
        let seed_refresh_interval = self.config.detector.gossip_interval;
        boot_with_options(
            self.config,
            self.handler,
            BootOptions {
                allow_network: true,
                accepting: self.accepting,
                wire_shapes,
                seed_refresh_interval,
                extra_discoveries: self.discoveries,
                custom_membership: self.membership,
                custom_membership_termination: self.membership_termination,
                seed_discovery_override: None,
            },
        )
        .await
    }
}

impl FabricHandle {
    pub fn builder(config: FabricSettings, handler: Arc<dyn MailboxHandler>) -> FabricBuilder {
        FabricBuilder::new(config, handler)
    }
}
