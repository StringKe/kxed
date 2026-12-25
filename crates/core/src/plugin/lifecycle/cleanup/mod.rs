mod hook;

use crate::plugin::lifecycle::{ManagerState, PluginManager, PluginNode};
use crate::plugin::{
    AppState, CleanupBarrier, LifecyclePhase, PluginError, PluginPhase, PluginResult, PluginStop,
};
use hook::{HookOutcome, bounded_hook, completion_barrier_hook};
use std::time::{Duration, Instant};

/// begin_drain 只负责停止接纳，把它限制在总窗口的一小段，剩下的留给真正的收尾。
const BEGIN_DRAIN_SHARE: f32 = 0.25;
/// drain 阶段超时耗尽共享 deadline 时，shutdown 阶段（关数据库连接池、释放外部资源等）仍保底这段独立收尾窗口。
const SHUTDOWN_CLEANUP_FLOOR: Duration = Duration::from_secs(3);
/// 每个插件在 `shutdown` 阶段的保底窗口，避免前序插件耗尽共享期限导致后序插件（如 RedisPlugin）拿到 `0ns` 立即超时。
const PER_PLUGIN_SHUTDOWN_FLOOR: Duration = Duration::from_millis(500);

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

    /// 停止接纳与收尾必须分成两轮：transport 的 drain 关闭连接且排在其他 plugin 的 drain 之前，单轮下其他 plugin 就没有「已停止接纳、连接仍可写」的窗口给客户端发最后一帧。
    async fn begin_drain_nodes(&mut self, deadline: Instant) -> Vec<PluginError> {
        let mut errors = Vec::new();
        let count = u32::try_from(self.started.len()).unwrap_or(u32::MAX).max(1);
        let round = deadline
            .saturating_duration_since(Instant::now())
            .mul_f32(BEGIN_DRAIN_SHARE);
        let share = round / count;
        for position in self.started.iter().rev().copied() {
            // 单体预算按已启动 plugin 数均分并受总 deadline 约束，避免卡死的 plugin 耗尽整个 drain 窗口；
            // hook 看到的 deadline 就是它被截断的时刻，按 `remaining()` 规划的工作不会越过上限。
            let bound = deadline.min(Instant::now() + share);
            let total = self.shutdown_timeout;
            let state = self.app_state.clone();
            let node = &mut self.nodes[position];
            let outcome = run_stop_hook(node, state, bound, total, PluginPhase::BeginDrain).await;
            record(node, PluginPhase::BeginDrain, outcome, &mut errors);
        }
        errors
    }

    async fn drain_nodes(&mut self, deadline: Instant) -> Vec<PluginError> {
        // drain 期间 accepting 必须保持真：它同时表达「本机是有效的放置与执行成员」，提前关掉会让已接纳的 Resident 调用、Event emit 与本机 Task 在收尾前就失效。
        self.readiness.set_draining();
        let mut errors = self.begin_drain_nodes(deadline).await;
        for position in self.started.iter().rev().copied() {
            let total = self.shutdown_timeout;
            let state = self.app_state.clone();
            let node = &mut self.nodes[position];
            node.tasks.request_stop();
            node.health.not_ready_soft("plugin is draining");
            let outcome = run_stop_hook(node, state, deadline, total, PluginPhase::Drain).await;
            record(node, PluginPhase::Drain, outcome, &mut errors);
            let remaining = deadline.saturating_duration_since(Instant::now());
            let budget = node.tasks.drain_budget(total, remaining);
            errors.extend(node.tasks.finish(budget).await);
        }
        errors
    }

    async fn shutdown_nodes(&mut self, deadline: Instant) -> Vec<PluginError> {
        let floor = self.shutdown_timeout.min(SHUTDOWN_CLEANUP_FLOOR);
        let shutdown_deadline = deadline.max(cleanup_deadline(floor));
        let per_plugin_floor = self.shutdown_timeout.min(PER_PLUGIN_SHUTDOWN_FLOOR);
        let mut errors = Vec::new();
        for position in self.started.iter().rev().copied() {
            let total = self.shutdown_timeout;
            let state = self.app_state.clone();
            let node = &mut self.nodes[position];
            let hook_deadline = shutdown_deadline.max(cleanup_deadline(per_plugin_floor));
            let outcome =
                run_stop_hook(node, state, hook_deadline, total, PluginPhase::Shutdown).await;
            record(node, PluginPhase::Shutdown, outcome, &mut errors);
        }
        errors
    }
}

async fn run_stop_hook(
    node: &mut PluginNode,
    state: AppState,
    deadline: Instant,
    total: Duration,
    phase: PluginPhase,
) -> HookOutcome {
    let name = node.registration.id.name();
    let context = PluginStop::new(
        state,
        node.tasks.token(),
        deadline,
        total,
        phase,
        node.abandoned.clone().into(),
    );
    let barrier = match phase {
        PluginPhase::Drain => CleanupBarrier::Drain,
        PluginPhase::Shutdown => CleanupBarrier::Shutdown,
        _ => CleanupBarrier::None,
    };
    let plugin = &mut node.registration.plugin;
    if barrier != CleanupBarrier::None && node.registration.cleanup == barrier {
        return completion_barrier_hook(name, phase, || match phase {
            PluginPhase::Drain => plugin.drain(context),
            _ => plugin.shutdown(context),
        })
        .await;
    }
    let tasks = node.tasks.clone();
    bounded_hook(
        deadline,
        name,
        phase,
        move || tasks.request_stop(),
        || match phase {
            PluginPhase::BeginDrain => plugin.begin_drain(context),
            PluginPhase::Drain => plugin.drain(context),
            _ => plugin.shutdown(context),
        },
    )
    .await
}

fn record(
    node: &mut PluginNode,
    phase: PluginPhase,
    outcome: HookOutcome,
    errors: &mut Vec<PluginError>,
) {
    if outcome.abandoned && !node.abandoned.contains(&phase) {
        node.abandoned.push(phase);
    }
    if let Err(error) = outcome.result {
        node.health.fail(format!("{phase}: {error}"));
        errors.push(error);
    }
}

fn cleanup_deadline(timeout: Duration) -> Instant {
    Instant::now().checked_add(timeout).unwrap_or_else(|| {
        // 超大窗口沿用 Tokio duration timer 的溢出语义，不能在关闭准入后跳过清理。
        tokio::time::sleep(timeout).deadline().into_std()
    })
}

fn aggregate(errors: Vec<PluginError>) -> PluginResult {
    if errors.is_empty() {
        Ok(())
    } else {
        Err(PluginError::Shutdown { errors })
    }
}

#[cfg(test)]
mod tests;
