mod accept;
mod publish;
#[cfg(test)]
mod tests;

use crate::event::fanout::EventFanout;
use crate::event::{DEFAULT_MAX_EVENT_HOPS, EventMetricsSnapshot, Reject};
use crate::fabric::FabricHandle;
use kxed_core::plugin::{PluginActivation, PluginHealth};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

/// 事件扇出运行时服务：管理准入生命周期、本机有界队列投递、跨节点广播与指标读取。
pub struct EventService {
    fabric: FabricHandle,
    fanout: EventFanout,
    health: Option<PluginHealth>,
    open: AtomicBool,
    activation: OnceLock<PluginActivation>,
    command_process: bool,
    max_hops: u8,
}

impl EventService {
    pub(crate) fn new(
        fabric: FabricHandle,
        fanout: EventFanout,
        health: Option<PluginHealth>,
    ) -> Self {
        Self {
            fabric,
            fanout,
            health,
            open: AtomicBool::new(false),
            activation: OnceLock::new(),
            command_process: false,
            max_hops: DEFAULT_MAX_EVENT_HOPS,
        }
    }

    /// 标记当前进程为离线运维命令模式，拒绝投递含有进程内订阅者的事件。
    pub(crate) fn for_command_process(mut self, command_process: bool) -> Self {
        self.command_process = command_process;
        self
    }

    /// 配置事件级联最大跳数上限，防止订阅者相互发射导致无限循环。
    pub(crate) fn with_max_hops(mut self, max_hops: u8) -> Self {
        self.max_hops = max_hops.max(1);
        self
    }

    /// 返回当前生效的最大事件级联跳数上限。
    pub fn max_hops(&self) -> u8 {
        self.max_hops
    }

    /// 当前服务是否运行在离线运维命令进程中。
    pub fn is_in_command_process(&self) -> bool {
        self.command_process
    }

    /// 绑定全图激活屏障，在全图进入 Active 前拒绝事件准入；独立单测未绑定时默认放行。
    pub fn bind_activation(&self, activation: PluginActivation) {
        let _ = self.activation.set(activation);
    }

    /// 当前服务是否处于可接纳事件发布与远端帧投递的就绪状态。
    pub fn is_accepting(&self) -> bool {
        self.open.load(Ordering::Acquire)
            && !self.health.as_ref().is_some_and(PluginHealth::has_failed)
            && self.fabric.is_running()
            && self.fabric.is_accepting()
            && self
                .activation
                .get()
                .is_none_or(PluginActivation::is_active)
    }

    /// 读取当前事件扇出与队列拒绝计数快照。
    pub fn metrics_snapshot(&self) -> EventMetricsSnapshot {
        self.fanout
            .metrics()
            .snapshot(self.fanout.in_flight_bytes())
    }

    /// 渲染 `kxed_event_*` Prometheus 文本格式指标。
    pub fn render_metrics(&self) -> String {
        self.fanout.metrics().render(self.fanout.in_flight_bytes())
    }

    pub(crate) fn activate(&self) {
        self.open.store(true, Ordering::Release);
    }

    pub(crate) fn deactivate(&self) {
        self.open.store(false, Ordering::Release);
    }

    pub(crate) fn clear(&self) {
        self.fanout.clear();
    }

    fn require_accepting(&self) -> Result<(), Reject> {
        self.is_accepting().then_some(()).ok_or(Reject::Closed)
    }
}

impl Drop for EventService {
    fn drop(&mut self) {
        self.open.store(false, Ordering::Release);
    }
}
