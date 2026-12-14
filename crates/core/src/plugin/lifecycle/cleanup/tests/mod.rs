use super::*;
use crate::plugin::{Plugin, PluginDeclaration};
use std::sync::{Arc, Mutex};

mod abandon;
mod rerun;

type DrainLog = Arc<Mutex<Vec<String>>>;

macro_rules! phased_plugin {
    ($name:ident, $label:literal $(, $dependency:ident)?) => {
        struct $name {
            log: DrainLog,
            fails: bool,
        }

        impl Plugin for $name {
            fn declare(&self, _dependencies: &mut PluginDeclaration) {
                $( _dependencies.require::<$dependency>(); )?
            }

            async fn begin_drain(&mut self, _ctx: PluginStop) -> PluginResult {
                self.log.lock().unwrap().push(format!("{}.begin_drain", $label));
                if self.fails {
                    let failure = format!("{} stopped accepting", $label);
                    return Err(PluginError::message(failure));
                }
                Ok(())
            }

            async fn drain(&mut self, _ctx: PluginStop) -> PluginResult {
                self.log.lock().unwrap().push(format!("{}.drain", $label));
                Ok(())
            }
        }
    };
}

phased_plugin!(Alpha, "alpha");
phased_plugin!(Beta, "beta", Alpha);
phased_plugin!(Gamma, "gamma", Beta);

const EXPECTED: [&str; 6] = [
    "gamma.begin_drain",
    "beta.begin_drain",
    "alpha.begin_drain",
    "gamma.drain",
    "beta.drain",
    "alpha.drain",
];

fn three_plugins(log: &DrainLog, failing: &str) -> PluginManager {
    let alpha = Alpha {
        log: log.clone(),
        fails: failing == "alpha",
    };
    let beta = Beta {
        log: log.clone(),
        fails: failing == "beta",
    };
    let gamma = Gamma {
        log: log.clone(),
        fails: failing == "gamma",
    };
    let mut manager = PluginManager::new();
    manager.register(gamma).unwrap();
    manager.register(alpha).unwrap();
    manager.register(beta).unwrap();
    manager
}

/// transport 的 drain 会关闭连接，只有整轮 begin_drain 先于第一个 drain 完成，各 plugin 在 begin_drain 里给客户端发最后一帧时连接才还在。
#[tokio::test]
async fn every_begin_drain_completes_before_the_first_drain() {
    let log: DrainLog = Arc::new(Mutex::new(Vec::new()));
    let mut manager = three_plugins(&log, "");
    manager.boot().await.unwrap();
    manager.shutdown().await.unwrap();
    assert_eq!(*log.lock().unwrap(), EXPECTED);
}

struct ObservingDrain {
    readiness: crate::plugin::PluginReadiness,
    accepting: Arc<Mutex<Option<bool>>>,
}

impl Plugin for ObservingDrain {
    async fn drain(&mut self, _ctx: PluginStop) -> PluginResult {
        *self.accepting.lock().unwrap() = Some(self.readiness.is_ready());
        Ok(())
    }
}

struct FailingDrain;

impl Plugin for FailingDrain {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require::<ObservingDrain>();
    }

    async fn drain(&mut self, _ctx: PluginStop) -> PluginResult {
        Err(PluginError::message("transport drain timed out"))
    }
}

/// 逆拓扑序里先 drain 的 plugin 失败时，后面的 plugin 仍在收尾，accepting 必须保持真。
#[tokio::test]
async fn a_failed_drain_keeps_admission_open_for_the_remaining_drains() {
    let accepting = Arc::new(Mutex::new(None));
    let mut manager = PluginManager::new();
    let readiness = manager.readiness();
    manager
        .register(ObservingDrain {
            readiness,
            accepting: accepting.clone(),
        })
        .unwrap();
    manager.register(FailingDrain).unwrap();
    manager.boot().await.unwrap();
    let error = manager.shutdown().await.unwrap_err().to_string();
    assert!(error.contains("transport drain timed out"), "{error}");
    assert_eq!(*accepting.lock().unwrap(), Some(true));
    assert!(!manager.readiness().is_ready());
}

struct StopObserver(Arc<Mutex<Vec<bool>>>);

impl Plugin for StopObserver {
    async fn begin_drain(&mut self, ctx: PluginStop) -> PluginResult {
        self.0.lock().unwrap().push(ctx.stop_token().is_cancelled());
        Ok(())
    }

    async fn drain(&mut self, ctx: PluginStop) -> PluginResult {
        self.0.lock().unwrap().push(ctx.stop_token().is_cancelled());
        Ok(())
    }

    async fn shutdown(&mut self, ctx: PluginStop) -> PluginResult {
        self.0.lock().unwrap().push(ctx.stop_token().is_cancelled());
        ctx.stop_token().cancelled().await;
        Ok(())
    }
}

/// 没有 service task 的 plugin 在 request_stop 时没有 receiver，之后发给 hook 的 token 仍须已取消。
#[tokio::test]
async fn hooks_of_a_plugin_without_services_see_a_cancelled_stop_token() {
    let observed = Arc::new(Mutex::new(Vec::new()));
    let mut manager = PluginManager::new();
    manager.register(StopObserver(observed.clone())).unwrap();
    manager.boot().await.unwrap();
    tokio::time::timeout(crate::testing::EVENT_LIMIT, manager.shutdown())
        .await
        .expect("shutdown hook waited on a stop token that was never cancelled")
        .unwrap();
    assert_eq!(*observed.lock().unwrap(), [false, true, true]);
}

#[tokio::test]
async fn a_failed_begin_drain_still_runs_every_remaining_hook() {
    let log: DrainLog = Arc::new(Mutex::new(Vec::new()));
    let mut manager = three_plugins(&log, "beta");
    manager.boot().await.unwrap();
    let error = manager.shutdown().await.unwrap_err().to_string();
    assert!(error.contains("begin_drain"), "{error}");
    assert!(error.contains("beta stopped accepting"), "{error}");
    assert_eq!(*log.lock().unwrap(), EXPECTED);
}

struct BudgetObserver(Arc<Mutex<Vec<Duration>>>);

impl Plugin for BudgetObserver {
    async fn begin_drain(&mut self, ctx: PluginStop) -> PluginResult {
        self.0.lock().unwrap().push(ctx.remaining());
        Ok(())
    }

    async fn drain(&mut self, ctx: PluginStop) -> PluginResult {
        self.0.lock().unwrap().push(ctx.remaining());
        Ok(())
    }
}

/// begin_drain 在单体上限处被截断，context 报告的剩余时间必须是这个上限而不是总 deadline。
#[tokio::test]
async fn begin_drain_context_reports_its_own_bounded_budget() {
    let observed = Arc::new(Mutex::new(Vec::new()));
    let mut manager = PluginManager::new();
    manager.set_shutdown_timeout(Duration::from_secs(8));
    manager.register(BudgetObserver(observed.clone())).unwrap();
    manager.boot().await.unwrap();
    manager.shutdown().await.unwrap();
    let observed = observed.lock().unwrap();
    assert!(observed[0] <= Duration::from_secs(2), "{observed:?}");
    assert!(observed[1] > Duration::from_secs(2), "{observed:?}");
}

struct ExhaustedDrainShutdownProbe {
    remaining: Arc<Mutex<Option<Duration>>>,
}

impl Plugin for ExhaustedDrainShutdownProbe {
    async fn drain(&mut self, _ctx: PluginStop) -> PluginResult {
        std::future::pending::<()>().await;
        Ok(())
    }

    async fn shutdown(&mut self, ctx: PluginStop) -> PluginResult {
        *self.remaining.lock().unwrap() = Some(ctx.remaining());
        tokio::task::yield_now().await;
        Ok(())
    }
}

/// drain 超时耗尽共享 deadline 后，shutdown 阶段仍拿到独立保底清理窗口，不会因为 remaining=0 立即超时。
#[tokio::test]
async fn shutdown_nodes_keeps_a_cleanup_floor_after_drain_exhausts_deadline() {
    let remaining = Arc::new(Mutex::new(None));
    let mut manager = PluginManager::new();
    manager.set_shutdown_timeout(Duration::from_millis(200));
    manager
        .register(ExhaustedDrainShutdownProbe {
            remaining: remaining.clone(),
        })
        .unwrap();
    manager.boot().await.unwrap();
    let error = manager.shutdown().await.unwrap_err().to_string();
    assert!(error.contains("during drain"), "{error}");
    assert!(
        !error.contains("during shutdown"),
        "shutdown should have a cleanup floor even after drain timed out: {error}"
    );
    let left = remaining.lock().unwrap().expect("shutdown must run");
    assert!(left > Duration::ZERO, "shutdown received zero budget");
}

struct ExhaustingShutdownPlugin {
    exhaust_for: Duration,
}

impl Plugin for ExhaustingShutdownPlugin {
    async fn shutdown(&mut self, _ctx: PluginStop) -> PluginResult {
        tokio::time::sleep(self.exhaust_for).await;
        Ok(())
    }
}

struct TrailingShutdownPlugin {
    remaining: Arc<Mutex<Option<Duration>>>,
    ran: Arc<Mutex<bool>>,
}

impl Plugin for TrailingShutdownPlugin {
    async fn shutdown(&mut self, ctx: PluginStop) -> PluginResult {
        *self.remaining.lock().unwrap() = Some(ctx.remaining());
        tokio::time::sleep(Duration::from_millis(20)).await;
        *self.ran.lock().unwrap() = true;
        Ok(())
    }
}

/// 前序插件耗尽 `shutdown_deadline` 后，排后面的插件仍获保底窗口（不拿到 `0ns` 立即超时）。
#[tokio::test]
async fn trailing_shutdown_plugin_receives_per_plugin_floor_after_predecessor_exhausts_budget() {
    let remaining = Arc::new(Mutex::new(None));
    let ran = Arc::new(Mutex::new(false));
    let mut manager = PluginManager::new();
    manager.set_shutdown_timeout(Duration::from_millis(250));
    // reverse 启动顺序：先启动 Trailing，后启动 Exhausting，shutdown 时 Exhausting 先跑并耗尽总窗口。
    manager
        .register(TrailingShutdownPlugin {
            remaining: remaining.clone(),
            ran: ran.clone(),
        })
        .unwrap();
    manager
        .register(ExhaustingShutdownPlugin {
            exhaust_for: Duration::from_millis(320),
        })
        .unwrap();
    manager.boot().await.unwrap();
    let error = manager.shutdown().await.unwrap_err().to_string();
    assert!(
        !error.contains("TrailingShutdownPlugin"),
        "trailing plugin must receive per-plugin floor and succeed: {error}"
    );
    let left = remaining
        .lock()
        .unwrap()
        .expect("trailing shutdown must run");
    assert!(left >= Duration::from_millis(100), "left={left:?}");
    assert!(*ran.lock().unwrap(), "trailing shutdown must complete");
}
