#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HealthVerdict {
    Ready,
    NotReady,
}

/// 依赖探测的去抖：抖动只该让 readiness 转红，所以降级要求连续失败达到阈值、恢复只要一次成功。
/// 调用方拿到 `NotReady` 时应走 `PluginHealth::not_ready_soft`，不关闭 admission。
#[derive(Debug)]
pub struct HealthGate {
    threshold: u32,
    consecutive_failures: u32,
    degraded: bool,
}

impl HealthGate {
    /// 阈值 0 按 1 处理。
    pub fn new(threshold: u32) -> Self {
        Self {
            threshold: threshold.max(1),
            consecutive_failures: 0,
            degraded: false,
        }
    }

    pub fn is_degraded(&self) -> bool {
        self.degraded
    }

    /// 只在状态翻转时返回 verdict，持续健康或持续降级都返回 `None`。
    pub fn record(&mut self, healthy: bool) -> Option<HealthVerdict> {
        if healthy {
            self.consecutive_failures = 0;
            if !self.degraded {
                return None;
            }
            self.degraded = false;
            return Some(HealthVerdict::Ready);
        }
        self.consecutive_failures = self.consecutive_failures.saturating_add(1);
        if self.degraded || self.consecutive_failures < self.threshold {
            return None;
        }
        self.degraded = true;
        Some(HealthVerdict::NotReady)
    }
}
