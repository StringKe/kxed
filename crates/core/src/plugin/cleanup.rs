use super::lifecycle::{ManagerState, PluginManager};
use super::trace::{hook_failed, hook_finished, hook_started};
use super::{
    CleanupBarrier, LifecyclePhase, PluginDrain, PluginError, PluginFuture, PluginPhase,
    PluginResult, PluginShutdown,
};
use futures_util::FutureExt;
use std::panic::AssertUnwindSafe;
use std::time::Instant;

impl PluginManager {
    pub async fn shutdown(&mut self) -> PluginResult {
        if self.state == ManagerState::Stopped {
            return Ok(());
        }
        self.begin_shutdown();
        let deadline = Instant::now() + self.shutdown_timeout;
        let mut errors = if self.state == ManagerState::Drained {
            Vec::new()
        } else {
            self.drain_nodes(deadline).await
        };
        self.state = ManagerState::Drained;
        self.lifecycle.set(LifecyclePhase::Drained);
        self.lifecycle.set(LifecyclePhase::Stopping);
        errors.extend(self.shutdown_nodes(deadline).await);
        self.app_state.clear();
        drop(self.app_guard.take());
        self.started.clear();
        self.state = ManagerState::Stopped;
        let result = aggregate(errors);
        self.lifecycle.set(if result.is_ok() {
            LifecyclePhase::Stopped
        } else {
            LifecyclePhase::Failed
        });
        result
    }

    pub(super) async fn rollback(&mut self, primary: PluginError) -> PluginError {
        self.begin_shutdown();
        let deadline = Instant::now() + self.shutdown_timeout;
        let mut errors = self.drain_nodes(deadline).await;
        self.state = ManagerState::Drained;
        self.lifecycle.set(LifecyclePhase::Drained);
        self.lifecycle.set(LifecyclePhase::Stopping);
        errors.extend(self.shutdown_nodes(deadline).await);
        self.app_state.clear();
        drop(self.app_guard.take());
        self.started.clear();
        self.state = ManagerState::Stopped;
        self.lifecycle.set(LifecyclePhase::Failed);
        if errors.is_empty() {
            primary
        } else {
            PluginError::Rollback {
                primary: Box::new(primary),
                errors,
            }
        }
    }

    async fn drain_nodes(&mut self, deadline: Instant) -> Vec<PluginError> {
        let _ = self.readiness.set_accepting(false);
        let mut errors = Vec::new();
        for position in self.started.iter().rev().copied() {
            let node = &mut self.nodes[position];
            let name = node.registration.id.name();
            node.tasks.request_stop();
            node.health.set_ready(false);
            let context = PluginDrain::new(self.app_state.clone(), node.tasks.token(), deadline);
            let completion_barrier = node.registration.cleanup == CleanupBarrier::Drain;
            let result = if completion_barrier {
                completion_barrier_hook(name, PluginPhase::Drain, || {
                    node.registration.plugin.drain(context)
                })
                .await
            } else {
                bounded_hook(deadline, name, PluginPhase::Drain, || {
                    node.registration.plugin.drain(context)
                })
                .await
            };
            if let Err(error) = result {
                node.health.fail(format!("drain: {error}"));
                errors.push(error);
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            errors.extend(node.tasks.finish(remaining).await);
        }
        errors
    }

    async fn shutdown_nodes(&mut self, deadline: Instant) -> Vec<PluginError> {
        let mut errors = Vec::new();
        for position in self.started.iter().rev().copied() {
            let node = &mut self.nodes[position];
            let name = node.registration.id.name();
            let context = PluginShutdown::new(self.app_state.clone(), node.tasks.token(), deadline);
            let completion_barrier = node.registration.cleanup == CleanupBarrier::Shutdown;
            let result = if completion_barrier {
                completion_barrier_hook(name, PluginPhase::Shutdown, || {
                    node.registration.plugin.shutdown(context)
                })
                .await
            } else {
                bounded_hook(deadline, name, PluginPhase::Shutdown, || {
                    node.registration.plugin.shutdown(context)
                })
                .await
            };
            if let Err(error) = result {
                node.health.fail(format!("shutdown: {error}"));
                errors.push(error);
            }
        }
        errors
    }
}

async fn bounded_hook<'a>(
    deadline: Instant,
    plugin: &'static str,
    phase: PluginPhase,
    factory: impl FnOnce() -> PluginFuture<'a>,
) -> PluginResult {
    let timeout = deadline.saturating_duration_since(Instant::now());
    hook_started(plugin, phase);
    let hook = super::trace::run_hook(factory);
    tokio::pin!(hook);
    let deadline = tokio::time::sleep_until(deadline.into());
    tokio::pin!(deadline);
    let guarded = AssertUnwindSafe(async {
        tokio::select! {
            biased;
            result = &mut hook => Ok(result),
            _ = &mut deadline => Err(()),
        }
    })
    .catch_unwind()
    .await;
    match guarded {
        Ok(Ok(result)) => {
            hook_finished(plugin, phase, &result);
            result.map_err(|source| PluginError::lifecycle(plugin, phase, source))
        }
        Ok(Err(_)) => {
            let error = PluginError::LifecycleTimeout {
                plugin,
                phase,
                timeout,
            };
            hook_failed(plugin, phase, &error);
            Err(error)
        }
        Err(_) => {
            let source = PluginError::message("plugin lifecycle hook panicked");
            hook_failed(plugin, phase, &source);
            Err(PluginError::lifecycle(plugin, phase, source))
        }
    }
}

async fn completion_barrier_hook<'a>(
    plugin: &'static str,
    phase: PluginPhase,
    factory: impl FnOnce() -> PluginFuture<'a>,
) -> PluginResult {
    hook_started(plugin, phase);
    let guarded = AssertUnwindSafe(super::trace::run_hook(factory))
        .catch_unwind()
        .await;
    match guarded {
        Ok(result) => {
            hook_finished(plugin, phase, &result);
            result.map_err(|source| PluginError::lifecycle(plugin, phase, source))
        }
        Err(_) => {
            let source = PluginError::message("plugin lifecycle hook panicked");
            hook_failed(plugin, phase, &source);
            Err(PluginError::lifecycle(plugin, phase, source))
        }
    }
}

fn aggregate(errors: Vec<PluginError>) -> PluginResult {
    if errors.is_empty() {
        Ok(())
    } else {
        Err(PluginError::Shutdown { errors })
    }
}
