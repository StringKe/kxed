use kxed::plugin::{
    Plugin, PluginBuild, PluginDependencies, PluginDrain, PluginFuture, PluginReady, PluginResult,
    PluginShutdown, PluginStart, PluginTasks,
};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const WORK_CAPACITY: usize = 8;

#[derive(Default)]
pub struct LifecycleState {
    ready: AtomicBool,
    service_ticks: AtomicU64,
    work_started: AtomicU64,
    work_completed: AtomicU64,
    active_work: AtomicUsize,
    lifecycle: Mutex<Vec<&'static str>>,
}

#[derive(kxed::serde::Serialize)]
#[serde(crate = "kxed::serde")]
pub struct StatusSnapshot {
    ready: bool,
    service_ticks: u64,
    work_started: u64,
    work_completed: u64,
    active_work: usize,
    lifecycle: Vec<&'static str>,
}

impl LifecycleState {
    pub fn snapshot(&self) -> StatusSnapshot {
        StatusSnapshot {
            ready: self.ready.load(Ordering::Acquire),
            service_ticks: self.service_ticks.load(Ordering::Relaxed),
            work_started: self.work_started.load(Ordering::Relaxed),
            work_completed: self.work_completed.load(Ordering::Relaxed),
            active_work: self.active_work.load(Ordering::Acquire),
            lifecycle: self
                .lifecycle
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone(),
        }
    }

    fn record(&self, event: &'static str) {
        self.lifecycle
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(event);
        println!("plugin lifecycle: {event}");
    }

    fn set_ready(&self, ready: bool) {
        self.ready.store(ready, Ordering::Release);
    }

    fn begin_work(self: &Arc<Self>) -> ActiveWork {
        self.work_started.fetch_add(1, Ordering::Relaxed);
        self.active_work.fetch_add(1, Ordering::AcqRel);
        ActiveWork(self.clone())
    }
}

struct ActiveWork(Arc<LifecycleState>);

impl Drop for ActiveWork {
    fn drop(&mut self) {
        self.0.active_work.fetch_sub(1, Ordering::AcqRel);
    }
}

pub struct WorkControl {
    tasks: PluginTasks,
    capacity: Arc<kxed::tokio::sync::Semaphore>,
    next_id: AtomicU64,
}

pub enum WorkAdmission {
    Accepted(u64),
    Full,
    Unavailable(String),
}

impl WorkControl {
    fn new(tasks: PluginTasks) -> Self {
        Self {
            tasks,
            capacity: Arc::new(kxed::tokio::sync::Semaphore::new(WORK_CAPACITY)),
            next_id: AtomicU64::new(1),
        }
    }

    pub fn submit(&self, state: Arc<LifecycleState>, millis: u64) -> WorkAdmission {
        let Ok(permit) = self.capacity.clone().try_acquire_owned() else {
            return WorkAdmission::Full;
        };
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let result = self.tasks.spawn(format!("manual-work-{id}"), async move {
            let _permit = permit;
            let _active = state.begin_work();
            kxed::tokio::time::sleep(Duration::from_millis(millis)).await;
            state.work_completed.fetch_add(1, Ordering::Relaxed);
            Ok(())
        });
        match result {
            Ok(()) => WorkAdmission::Accepted(id),
            Err(error) => WorkAdmission::Unavailable(error.to_string()),
        }
    }
}

pub struct StatePlugin;

impl Plugin for StatePlugin {
    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        let state = ctx.provide(LifecycleState::default())?;
        state.record("state:build");
        Ok(())
    }

    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            ctx.state::<LifecycleState>()?.record("state:start");
            Ok(())
        })
    }

    fn ready<'a>(&'a mut self, ctx: PluginReady) -> PluginFuture<'a> {
        Box::pin(async move {
            ctx.state::<LifecycleState>()?.record("state:ready");
            Ok(())
        })
    }

    fn drain<'a>(&'a mut self, ctx: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async move {
            ctx.state::<LifecycleState>()?.record("state:drain");
            Ok(())
        })
    }

    fn shutdown<'a>(&'a mut self, ctx: PluginShutdown) -> PluginFuture<'a> {
        Box::pin(async move {
            ctx.state::<LifecycleState>()?.record("state:shutdown");
            Ok(())
        })
    }
}

pub struct AuditPlugin;

impl Plugin for AuditPlugin {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.require::<StatePlugin>();
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        ctx.state::<LifecycleState>()?.record("audit:build");
        Ok(())
    }

    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            ctx.state::<LifecycleState>()?.record("audit:start");
            Ok(())
        })
    }

    fn ready<'a>(&'a mut self, ctx: PluginReady) -> PluginFuture<'a> {
        Box::pin(async move {
            ctx.state::<LifecycleState>()?.record("audit:ready");
            Ok(())
        })
    }

    fn drain<'a>(&'a mut self, ctx: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async move {
            ctx.state::<LifecycleState>()?.record("audit:drain");
            Ok(())
        })
    }

    fn shutdown<'a>(&'a mut self, ctx: PluginShutdown) -> PluginFuture<'a> {
        Box::pin(async move {
            ctx.state::<LifecycleState>()?.record("audit:shutdown");
            Ok(())
        })
    }
}

pub struct WorkPlugin;

impl Plugin for WorkPlugin {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.require::<StatePlugin>().after::<AuditPlugin>();
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        ctx.state::<LifecycleState>()?.record("work:build");
        Ok(())
    }

    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            let state = ctx.state::<LifecycleState>()?;
            state.record("work:start");
            ctx.provide(WorkControl::new(ctx.tasks()?))?;
            let service_state = state.clone();
            let stop = ctx.stop_token();
            ctx.spawn("heartbeat-service", async move {
                let mut interval = kxed::tokio::time::interval(Duration::from_secs(1));
                interval.set_missed_tick_behavior(kxed::tokio::time::MissedTickBehavior::Skip);
                loop {
                    kxed::tokio::select! {
                        _ = stop.cancelled() => return Ok(()),
                        _ = interval.tick() => {
                            service_state.service_ticks.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
            })?;
            Ok(())
        })
    }

    fn ready<'a>(&'a mut self, ctx: PluginReady) -> PluginFuture<'a> {
        Box::pin(async move {
            ctx.state::<WorkControl>()?;
            let state = ctx.state::<LifecycleState>()?;
            state.set_ready(true);
            state.record("work:ready");
            Ok(())
        })
    }

    fn drain<'a>(&'a mut self, ctx: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async move {
            let state = ctx.state::<LifecycleState>()?;
            state.set_ready(false);
            state.record("work:drain");
            Ok(())
        })
    }

    fn shutdown<'a>(&'a mut self, ctx: PluginShutdown) -> PluginFuture<'a> {
        Box::pin(async move {
            ctx.state::<LifecycleState>()?.record("work:shutdown");
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed::plugin::LifecyclePhase;
    use kxed::testing::PluginHarness;

    #[test]
    fn harness_observes_lifecycle_work_and_reverse_shutdown() {
        kxed::tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(harness_behavior());
    }

    async fn harness_behavior() {
        let mut running = PluginHarness::new()
            .plugin(StatePlugin)
            .plugin(AuditPlugin)
            .plugin(WorkPlugin)
            .boot()
            .await
            .unwrap();

        assert_eq!(running.lifecycle_phase(), LifecyclePhase::Ready);
        assert!(running.readiness().is_ready());
        assert!(running.status::<WorkPlugin>().unwrap().ready);

        let state = running.require_state::<LifecycleState>().unwrap();
        let work = running.require_state::<WorkControl>().unwrap();
        assert!(matches!(
            work.submit(state.clone(), 1),
            WorkAdmission::Accepted(1)
        ));
        // work 跑在独立 task 上，满载时的调度延迟没有上界，只能轮询完成条件。
        let deadline = kxed::tokio::time::Instant::now() + Duration::from_secs(5);
        let snapshot = loop {
            let snapshot = state.snapshot();
            if snapshot.work_completed == 1 && snapshot.active_work == 0 {
                break snapshot;
            }
            assert!(
                kxed::tokio::time::Instant::now() < deadline,
                "work did not finish within 5s"
            );
            kxed::tokio::time::sleep(Duration::from_millis(5)).await;
        };
        assert_eq!(snapshot.work_started, 1);

        running.shutdown().await.unwrap();
        assert!(running.is_shutdown());
        assert_eq!(running.lifecycle_phase(), LifecyclePhase::Stopped);
        assert_eq!(
            state.snapshot().lifecycle,
            [
                "state:build",
                "audit:build",
                "work:build",
                "state:start",
                "audit:start",
                "work:start",
                "state:ready",
                "audit:ready",
                "work:ready",
                "work:drain",
                "audit:drain",
                "state:drain",
                "work:shutdown",
                "audit:shutdown",
                "state:shutdown",
            ]
        );
    }
}
