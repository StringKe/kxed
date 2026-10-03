use super::TaskMetrics;
use std::sync::atomic::{AtomicU64, Ordering};

/// 控制面并发名额拒绝的原因，与 `REASONS` 顺序一一对应。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ControlRejection {
    StorageGate,
    ResultPolls,
}

#[derive(Default)]
pub(super) struct ControlMetrics([AtomicU64; 2]);

const REASONS: [&str; 2] = ["storage_gate", "result_polls"];

impl ControlMetrics {
    pub(super) fn render(&self, output: &mut String) {
        super::render::write_single_labeled(
            output,
            "kxed_task_control_rejected_total",
            "Task control requests rejected before reaching storage, by reason.",
            "reason",
            &REASONS,
            &self.0,
        );
    }
}

impl TaskMetrics {
    pub(crate) fn record_control_rejected(&self, reason: ControlRejection) {
        self.control.0[reason as usize].fetch_add(1, Ordering::Relaxed);
    }
}
