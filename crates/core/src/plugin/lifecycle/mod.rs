mod api;
mod cleanup;
mod drop_guard;

use super::graph::{resolve_graph, PluginRegistry, RegisteredPlugin};
use super::health::{PluginHealth, PluginReadiness};
use super::task_group::TaskGroup;
use super::trace::{catch_sync, hook_finished, hook_started, run_hook};
use super::{
    AppState, LifecyclePhase, PluginBuild, PluginError, PluginLifecycle, PluginPhase, PluginReady,
    PluginResult, PluginStart,
};
use crate::request::HttpPipelineRegistry;
use std::time::Duration;
use tokio::sync::OwnedMutexGuard;

pub(super) struct PluginNode {
    pub(super) registration: RegisteredPlugin,
    pub(super) health: PluginHealth,
    pub(super) tasks: TaskGroup,
}

impl PluginNode {
    fn new(registration: RegisteredPlugin, readiness: &PluginReadiness) -> Self {
        let health = readiness.health(registration.id.name());
        let tasks = TaskGroup::new(
            registration.id.name(),
            health.clone(),
            readiness.activation(),
        );
        Self {
            registration,
            health,
            tasks,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ManagerState {
    Registering,
    Built,
    Started,
    Ready,
    Drained,
    Stopped,
}

impl ManagerState {
    fn name(self) -> &'static str {
        match self {
            Self::Registering => "registering",
            Self::Built => "built",
            Self::Started => "started",
            Self::Ready => "ready",
            Self::Drained => "drained",
            Self::Stopped => "stopped",
        }
    }
}

/// 独立 composition root 的 Plugin dependency graph、lifecycle、health 与 task owner。
/// `kxed` facade 和自定义 assembly 使用同一实现。
pub struct PluginManager {
    pub(super) registry: Option<PluginRegistry>,
    pub(super) nodes: Vec<PluginNode>,
    pub(super) order: Vec<usize>,
    pub(super) started: Vec<usize>,
    pub(super) state: ManagerState,
    pub(super) app_state: AppState,
    pub(super) readiness: PluginReadiness,
    pub(super) lifecycle: PluginLifecycle,
    pub(super) http: HttpPipelineRegistry,
    pub(super) shutdown_timeout: Duration,
    pub(super) drop_guard: bool,
    pub(super) app_guard: Option<OwnedMutexGuard<()>>,
}

impl PluginManager {
    pub fn begin_shutdown(&self) {
        // 只翻 draining：accepting 表达「本机仍是有效的放置与执行成员」，要留到 drain 结束才关。
        self.readiness.set_draining();
        if self.state != ManagerState::Stopped {
            self.lifecycle.set(LifecyclePhase::Draining);
        }
        for position in &self.started {
            let node = &self.nodes[*position];
            node.health.not_ready_soft("plugin is draining");
        }
    }

    pub fn build(&mut self) -> PluginResult {
        self.ensure(ManagerState::Registering, "build")?;
        self.lifecycle.set(LifecyclePhase::Building);
        let registry = self
            .registry
            .take()
            .expect("registry exists while building");
        let (registrations, mut errors) = registry.into_parts();
        if !errors.is_empty() {
            self.app_state.clear();
            drop(self.app_guard.take());
            self.state = ManagerState::Stopped;
            self.lifecycle.set(LifecyclePhase::Failed);
            return Err(if errors.len() == 1 {
                errors.remove(0)
            } else {
                PluginError::Registration { errors }
            });
        }
        self.order = match resolve_graph(&registrations) {
            Ok(order) => order,
            Err(error) => {
                self.app_state.clear();
                drop(self.app_guard.take());
                self.state = ManagerState::Stopped;
                self.lifecycle.set(LifecyclePhase::Failed);
                return Err(error);
            }
        };
        let readiness = self.readiness.clone();
        self.nodes = registrations
            .into_iter()
            .map(|registration| PluginNode::new(registration, &readiness))
            .collect();
        self.readiness.install(
            self.order
                .iter()
                .map(|position| self.nodes[*position].health.clone())
                .collect(),
        );
        for position in self.order.clone() {
            let name = self.nodes[position].registration.id.name();
            let mut context = PluginBuild::new(name, self.app_state.clone());
            hook_started(name, PluginPhase::Build);
            let result =
                catch_sync(|| self.nodes[position].registration.plugin.build(&mut context));
            hook_finished(name, PluginPhase::Build, &result);
            if let Err(source) = result {
                self.nodes[position].health.fail(format!("build: {source}"));
                self.app_state.clear();
                drop(self.app_guard.take());
                self.state = ManagerState::Stopped;
                self.lifecycle.set(LifecyclePhase::Failed);
                return Err(PluginError::lifecycle(name, PluginPhase::Build, source));
            }
        }
        self.state = ManagerState::Built;
        self.lifecycle.set(LifecyclePhase::Built);
        Ok(())
    }

    pub async fn start(&mut self) -> PluginResult {
        self.ensure(ManagerState::Built, "start")?;
        self.lifecycle.set(LifecyclePhase::Starting);
        for (rank, position) in self.order.clone().into_iter().enumerate() {
            self.started.push(position);
            let name = self.nodes[position].registration.id.name();
            let (context, gate) = PluginStart::new(
                name,
                rank,
                self.app_state.clone(),
                self.nodes[position].health.clone(),
                self.nodes[position].tasks.clone(),
                self.http.clone(),
            );
            hook_started(name, PluginPhase::Start);
            let result = run_hook(|| self.nodes[position].registration.plugin.start(context)).await;
            gate.close();
            hook_finished(name, PluginPhase::Start, &result);
            if let Err(source) = result {
                self.nodes[position].health.fail(format!("start: {source}"));
                let primary = PluginError::lifecycle(name, PluginPhase::Start, source);
                return Err(self.rollback(primary).await);
            }
        }
        self.state = ManagerState::Started;
        Ok(())
    }

    pub async fn ready(&mut self) -> PluginResult {
        self.ensure(ManagerState::Started, "mark ready")?;
        for (rank, position) in self.order.clone().into_iter().enumerate() {
            let name = self.nodes[position].registration.id.name();
            let (context, gate) = PluginReady::new(
                name,
                rank,
                self.app_state.clone(),
                self.nodes[position].health.clone(),
                self.nodes[position].tasks.clone(),
                self.http.clone(),
            );
            hook_started(name, PluginPhase::Ready);
            let result = run_hook(|| self.nodes[position].registration.plugin.ready(context)).await;
            gate.close();
            hook_finished(name, PluginPhase::Ready, &result);
            if let Err(source) = result {
                self.nodes[position].health.fail(format!("ready: {source}"));
                let primary = PluginError::lifecycle(name, PluginPhase::Ready, source);
                return Err(self.rollback(primary).await);
            }
            self.nodes[position].health.set_ready(true);
            if !self.nodes[position].health.is_ready() {
                let source = unready_reason(&self.nodes[position].health);
                let primary = PluginError::lifecycle(name, PluginPhase::Ready, source);
                return Err(self.rollback(primary).await);
            }
        }
        self.readiness.activate_services();
        let mut startup_failure = None;
        for position in self.order.clone() {
            if let Err(source) = self.nodes[position].tasks.wait_services_started().await {
                if startup_failure.is_none() {
                    startup_failure = Some((position, source));
                }
            }
        }
        if let Some((position, source)) = startup_failure {
            let name = self.nodes[position].registration.id.name();
            let primary = PluginError::lifecycle(name, PluginPhase::Ready, source);
            return Err(self.rollback(primary).await);
        }
        for position in self.order.clone() {
            if !self.nodes[position].health.is_ready() {
                let name = self.nodes[position].registration.id.name();
                let source = unready_reason(&self.nodes[position].health);
                let primary = PluginError::lifecycle(name, PluginPhase::Ready, source);
                return Err(self.rollback(primary).await);
            }
        }
        if !self.readiness.set_accepting(true) {
            let primary = self.activation_rejection();
            return Err(self.rollback(primary).await);
        }
        self.state = ManagerState::Ready;
        self.lifecycle.set(LifecyclePhase::Ready);
        Ok(())
    }

    pub async fn boot(&mut self) -> PluginResult {
        self.build()?;
        self.start().await?;
        self.ready().await
    }

    // 并发 health probe 可以在 set_accepting 被拒绝之后立刻恢复，此时没有不健康 plugin 可归因，仍必须 fail-closed 走 rollback
    fn activation_rejection(&self) -> PluginError {
        let unhealthy = self
            .order
            .iter()
            .copied()
            .find(|position| !self.nodes[*position].health.is_ready());
        match unhealthy {
            Some(position) => PluginError::lifecycle(
                self.nodes[position].registration.id.name(),
                PluginPhase::Ready,
                unready_reason(&self.nodes[position].health),
            ),
            None => PluginError::message(
                "admission activation was rejected by a concurrent plugin health change",
            ),
        }
    }

    pub(super) fn ensure(&self, expected: ManagerState, operation: &'static str) -> PluginResult {
        if self.state == expected {
            Ok(())
        } else {
            Err(self.invalid(operation))
        }
    }

    pub(super) fn invalid(&self, operation: &'static str) -> PluginError {
        PluginError::InvalidLifecycle {
            operation,
            state: self.state.name(),
        }
    }

    #[doc(hidden)]
    pub fn disarm_drop_spawn(&mut self) {
        self.drop_guard = false;
    }
}

// not_ready 与 not_ready_soft 只写 transient，不进 failures；只取 failures 会让回滚原因为空。
fn unready_reason(health: &PluginHealth) -> PluginError {
    let failures = health.failures();
    if !failures.is_empty() {
        return PluginError::message(failures.join("; "));
    }
    PluginError::message(
        health
            .transient_reason()
            .unwrap_or_else(|| "plugin reported not ready".to_string()),
    )
}

#[cfg(test)]
mod tests;
