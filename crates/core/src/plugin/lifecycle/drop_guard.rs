use crate::plugin::lifecycle::{ManagerState, PluginManager};
use crate::plugin::AppState;
use std::panic::{catch_unwind, AssertUnwindSafe};

struct ClearState(AppState);

impl Drop for ClearState {
    fn drop(&mut self) {
        self.0.clear();
    }
}

impl Drop for PluginManager {
    fn drop(&mut self) {
        if self.state == ManagerState::Stopped {
            return;
        }
        if !self.drop_guard {
            emergency_stop(self);
            return;
        }
        self.begin_shutdown();
        if self.started.is_empty() {
            emergency_stop(self);
            return;
        }
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            emergency_stop(self);
            return;
        };
        let mut replacement = Self::new();
        replacement.drop_guard = false;
        replacement.state = ManagerState::Stopped;
        let mut owned = std::mem::replace(self, replacement);
        owned.drop_guard = false;
        let clear_state = ClearState(owned.app_state.clone());
        handle.spawn(async move {
            let _clear_state = clear_state;
            if let Err(error) = owned.shutdown().await {
                tracing::error!(
                    target: "kxed::plugin",
                    error = %error,
                    "cancelled plugin lifecycle cleanup failed"
                );
            }
        });
    }
}

fn emergency_stop(manager: &mut PluginManager) {
    manager.begin_shutdown();
    let _ = manager.readiness.set_accepting(false);
    let started = std::mem::take(&mut manager.started);
    let mut nodes = std::mem::take(&mut manager.nodes)
        .into_iter()
        .map(Some)
        .collect::<Vec<_>>();
    for position in started.iter().rev().copied() {
        if let Some(node) = &nodes[position] {
            node.tasks.abort_all();
        }
    }
    for position in started.into_iter().rev() {
        if let Some(node) = nodes[position].take() {
            drop_node(node);
        }
    }
    for node in nodes.into_iter().flatten() {
        drop_node(node);
    }
    manager.app_state.clear();
    manager.order.clear();
    manager.state = ManagerState::Stopped;
    manager.lifecycle.set(crate::plugin::LifecyclePhase::Failed);
}

fn drop_node(node: crate::plugin::lifecycle::PluginNode) {
    let plugin = node.registration.id.name();
    if catch_unwind(AssertUnwindSafe(|| drop(node))).is_err() {
        tracing::error!(
            target: "kxed::plugin",
            plugin,
            phase = "emergency",
            status = "failed",
            "plugin emergency drop panicked"
        );
    }
}
