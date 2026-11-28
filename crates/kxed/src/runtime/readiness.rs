use super::metrics::metric_label;
use super::types::Runtime;
use crate::app::health_check::HealthCheckReport;
use crate::plugin::PluginReadiness;
use std::sync::atomic::Ordering;

struct Reasons {
    list: Vec<String>,
    limit: usize,
}

impl Reasons {
    /// 记下一条原因，返回是否已达上限；`is_ready` 取上限 1，保持逐项短路。
    fn full(&mut self, reason: impl Into<String>) -> bool {
        self.list.push(reason.into());
        self.list.len() >= self.limit
    }
}

impl Runtime {
    /// `/readyz` 503 正文的原因行。plugin 只给出名字，不输出 `transient_reason`：
    /// 原因文本可能含依赖地址，而 `/readyz` 在没有 management 端口时与业务同端口。
    pub(crate) fn not_ready_reasons(&self) -> Vec<String> {
        self.readiness_reasons(usize::MAX)
    }

    pub(crate) fn is_ready(&self) -> bool {
        self.readiness_reasons(1).is_empty()
    }

    fn readiness_reasons(&self, limit: usize) -> Vec<String> {
        let mut reasons = Reasons {
            list: Vec::new(),
            limit,
        };
        let readiness = self.plugin_readiness.as_ref();
        let draining = readiness.is_some_and(PluginReadiness::is_draining)
            || self.shutdown_requested()
            || self.is_retiring();
        if draining {
            if reasons.full("draining") {
                return reasons.list;
            }
        } else if !self.ready.load(Ordering::Acquire) && reasons.full("starting") {
            return reasons.list;
        }
        if !self.fabric.is_accepting() && reasons.full("fabric not accepting") {
            return reasons.list;
        }
        let mismatches = self.fabric.metrics().hello_version_mismatch_total();
        let agreement = self.fabric.resident_hosts().agreement().holds();
        if self
            .version_skew
            .blocks(mismatches, agreement, std::time::Instant::now())
            && reasons.full("fabric_version_mismatch")
        {
            return reasons.list;
        }
        if let Some(readiness) = readiness {
            let mut blocked = false;
            for status in readiness.statuses().iter().filter(|status| !status.ready) {
                blocked = true;
                if reasons.full(format!("plugin {}", metric_label(status.plugin))) {
                    return reasons.list;
                }
            }
            if !blocked && !readiness.is_ready() && reasons.full("plugin admission closed") {
                return reasons.list;
            }
        }
        let checks = self.plugin_state.get::<HealthCheckReport>();
        for name in checks.iter().flat_map(|report| report.failing()) {
            if reasons.full(format!("health check {}", metric_label(&name))) {
                return reasons.list;
            }
        }
        if !self.placement_is_ready() && reasons.full("placement degraded") {
            return reasons.list;
        }
        if !self.takeover_is_ready() && reasons.full("resident takeover pending") {
            return reasons.list;
        }
        if !self.task_errors.lock().is_empty() && reasons.full("runtime task failed") {
            return reasons.list;
        }
        if self.tasks.lock().iter().any(|task| task.is_finished()) {
            reasons.full("transport task exited");
        }
        reasons.list
    }
}
