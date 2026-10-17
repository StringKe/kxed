mod accept;
mod publish;
#[cfg(test)]
mod tests;

use crate::fanout::EventFanout;
use crate::{EventMetricsSnapshot, Reject};
use kxed_core::plugin::{PluginActivation, PluginHealth};
use kxed_fabric::FabricHandle;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

pub struct EventService {
    fabric: FabricHandle,
    fanout: EventFanout,
    health: Option<PluginHealth>,
    open: AtomicBool,
    activation: OnceLock<PluginActivation>,
    command_process: bool,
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
        }
    }

    /// 运维命令的进程不在集群里，本机订阅者又会随命令退出而中断：有缺省或 `every_process` 订阅者的事件在这里被拒绝。
    pub(crate) fn for_command_process(mut self, command_process: bool) -> Self {
        self.command_process = command_process;
        self
    }

    pub fn is_in_command_process(&self) -> bool {
        self.command_process
    }

    /// 全图 Active 之前必须拒绝准入：`ready()` 打开的 `open` 只表达本 plugin 自身状态，
    /// 早于全图启动屏障提交；没有绑定 activation 的路径（standalone 测试构造）视为一直 active，行为不变。
    pub fn bind_activation(&self, activation: PluginActivation) {
        let _ = self.activation.set(activation);
    }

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

    pub fn metrics_snapshot(&self) -> EventMetricsSnapshot {
        self.fanout
            .metrics()
            .snapshot(self.fanout.in_flight_bytes())
    }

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
