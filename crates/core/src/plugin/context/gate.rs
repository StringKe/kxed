use crate::plugin::{PluginError, PluginPhase, PluginResult};
use parking_lot::RwLock;
use std::sync::Arc;

/// hook 返回后上下文失效：plugin 留存的 `PluginRun` 克隆不能在 lifecycle 之外再 spawn 或注册 HTTP stage。
#[derive(Clone)]
pub(crate) struct ContextGate {
    plugin: &'static str,
    phase: PluginPhase,
    open: Arc<RwLock<bool>>,
}

pub(crate) struct ContextLease(ContextGate);

impl ContextLease {
    pub(crate) fn close(&self) {
        self.0.close();
    }
}

impl Drop for ContextLease {
    fn drop(&mut self) {
        self.0.close();
    }
}

impl ContextGate {
    pub(super) fn new(plugin: &'static str, phase: PluginPhase) -> (Self, ContextLease) {
        let gate = Self {
            plugin,
            phase,
            open: Arc::new(RwLock::new(true)),
        };
        (gate.clone(), ContextLease(gate))
    }

    pub(crate) fn close(&self) {
        *self.open.write() = false;
    }

    pub(super) fn phase(&self) -> PluginPhase {
        self.phase
    }

    pub(super) fn while_open<T>(
        &self,
        operation: impl FnOnce() -> PluginResult<T>,
    ) -> PluginResult<T> {
        let open = self.open.read();
        if !*open {
            return Err(PluginError::InactiveContext {
                plugin: self.plugin,
                phase: self.phase,
            });
        }
        operation()
    }

    pub(super) fn only_in(&self, operation: &'static str, expected: PluginPhase) -> PluginResult {
        if self.phase == expected {
            Ok(())
        } else {
            Err(PluginError::WrongPhase {
                plugin: self.plugin,
                operation,
                phase: self.phase,
                expected,
            })
        }
    }
}
