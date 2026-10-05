use crate::plugin::api::HookFuture;
use crate::plugin::lifecycle::{ManagerState, PluginManager};
use crate::plugin::trace::{hook_failed, hook_finished, hook_started};
use crate::plugin::{
    CleanupBarrier, LifecyclePhase, PluginDrain, PluginError, PluginPhase, PluginResult,
    PluginShutdown,
};
use futures_util::FutureExt;
use std::panic::AssertUnwindSafe;
use std::time::{Duration, Instant};

/// begin_drain 只负责停止接纳，把它限制在总窗口的一小段，剩下的留给真正的收尾。
const BEGIN_DRAIN_SHARE: f32 = 0.25;

impl PluginManager {
    pub async fn shutdown(&mut self) -> PluginResult {
        if self.state == ManagerState::Stopped {
            return Ok(());
        }
        self.begin_shutdown();
        let deadline = cleanup_deadline(self.shutdown_timeout);
        let mut errors = if self.state == ManagerState::Drained {
            Vec::new()
        } else {
            self.drain_nodes(deadline).await
        };
        self.state = ManagerState::Drained;
        self.lifecycle.set(LifecyclePhase::Stopping);
        let _ = self.readiness.set_accepting(false);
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
        let deadline = cleanup_deadline(self.shutdown_timeout);
        let mut errors = self.drain_nodes(deadline).await;
        self.state = ManagerState::Drained;
        self.lifecycle.set(LifecyclePhase::Stopping);
        let _ = self.readiness.set_accepting(false);
        errors.extend(self.shutdown_nodes(deadline).await);
        self.app_state.clear();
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

    /// 停止接纳与收尾必须分成两轮：transport 的 drain 关闭连接且排在其他 plugin 的 drain 之前，
    /// 单轮下其他 plugin 就没有「已停止接纳、连接仍可写」的窗口给客户端发最后一帧。
    async fn begin_drain_nodes(&mut self, deadline: Instant) -> Vec<PluginError> {
        let mut errors = Vec::new();
        let count = u32::try_from(self.started.len()).unwrap_or(u32::MAX).max(1);
        let round = deadline
            .saturating_duration_since(Instant::now())
            .mul_f32(BEGIN_DRAIN_SHARE);
        let share = round / count;
        for position in self.started.iter().rev().copied() {
            let node = &mut self.nodes[position];
            let name = node.registration.id.name();
            // 单体预算按本轮 plugin 数均分并被总 deadline 夹住，卡死的 plugin 吃不掉 drain 的窗口；
            // hook 看到的 deadline 就是它被截断的时刻，按 `remaining()` 规划的工作不会越过上限。
            let bound = deadline.min(Instant::now() + share);
            let context = PluginDrain::new(
                self.app_state.clone(),
                node.tasks.token(),
                bound,
                self.shutdown_timeout,
            );
            let result = bounded_hook(bound, name, PluginPhase::BeginDrain, || {
                node.registration.plugin.begin_drain(context)
            })
            .await;
            if let Err(error) = result {
                node.health.fail(format!("begin_drain: {error}"));
                errors.push(error);
            }
        }
        errors
    }

    async fn drain_nodes(&mut self, deadline: Instant) -> Vec<PluginError> {
        // drain 期间 accepting 必须保持真：它同时表达「本机是有效的放置与执行成员」，
        // 提前关掉会让已接纳的 Resident 调用、Event emit 与本机 Task 在收尾前就失效。
        self.readiness.set_draining();
        let mut errors = self.begin_drain_nodes(deadline).await;
        for position in self.started.iter().rev().copied() {
            let node = &mut self.nodes[position];
            let name = node.registration.id.name();
            node.tasks.request_stop();
            node.health.not_ready_soft("plugin is draining");
            let context = PluginDrain::new(
                self.app_state.clone(),
                node.tasks.token(),
                deadline,
                self.shutdown_timeout,
            );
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
            let budget = node.tasks.drain_budget(self.shutdown_timeout, remaining);
            errors.extend(node.tasks.finish(budget).await);
        }
        errors
    }

    async fn shutdown_nodes(&mut self, deadline: Instant) -> Vec<PluginError> {
        let mut errors = Vec::new();
        for position in self.started.iter().rev().copied() {
            let node = &mut self.nodes[position];
            let name = node.registration.id.name();
            let context = PluginShutdown::new(
                self.app_state.clone(),
                node.tasks.token(),
                deadline,
                self.shutdown_timeout,
            );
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

fn cleanup_deadline(timeout: Duration) -> Instant {
    Instant::now().checked_add(timeout).unwrap_or_else(|| {
        // 超大窗口沿用 Tokio duration timer 的溢出语义，不能在关闭准入后跳过清理。
        tokio::time::sleep(timeout).deadline().into_std()
    })
}

async fn bounded_hook<'a>(
    deadline: Instant,
    plugin: &'static str,
    phase: PluginPhase,
    factory: impl FnOnce() -> HookFuture<'a>,
) -> PluginResult {
    let timeout = deadline.saturating_duration_since(Instant::now());
    hook_started(plugin, phase);
    let hook = crate::plugin::trace::run_hook(factory);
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
            // hook future 在当前 await 点被直接丢弃，plugin 收不到取消回调，未完成的清理也不会重试。
            tracing::warn!(
                plugin,
                phase = %phase,
                "plugin lifecycle hook exceeded the shutdown deadline and was cancelled; unfinished cleanup is not retried"
            );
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
    factory: impl FnOnce() -> HookFuture<'a>,
) -> PluginResult {
    hook_started(plugin, phase);
    let guarded = AssertUnwindSafe(crate::plugin::trace::run_hook(factory))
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

#[cfg(test)]
mod rerun_tests;
#[cfg(test)]
mod tests;
