use super::*;
use crate::plugin::{Plugin, PluginDependencies};
use std::sync::{Arc, Mutex};

type DrainLog = Arc<Mutex<Vec<String>>>;

macro_rules! phased_plugin {
    ($name:ident, $label:literal $(, $dependency:ident)?) => {
        struct $name {
            log: DrainLog,
            fails: bool,
        }

        impl Plugin for $name {
            fn dependencies(&self, _dependencies: &mut PluginDependencies) {
                $( _dependencies.require::<$dependency>(); )?
            }

            fn begin_drain<'a>(&'a mut self, _ctx: PluginDrain) -> PluginFuture<'a> {
                Box::pin(async move {
                    self.log.lock().unwrap().push(format!("{}.begin_drain", $label));
                    if self.fails {
                        let failure = format!("{} stopped accepting", $label);
                        return Err(PluginError::message(failure));
                    }
                    Ok(())
                })
            }

            fn drain<'a>(&'a mut self, _ctx: PluginDrain) -> PluginFuture<'a> {
                Box::pin(async move {
                    self.log.lock().unwrap().push(format!("{}.drain", $label));
                    Ok(())
                })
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

/// transport 的 drain 会关闭连接，只有整轮 begin_drain 先于第一个 drain 完成，
/// 各 plugin 在 begin_drain 里给客户端发最后一帧时连接才还在。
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
    fn drain<'a>(&'a mut self, _ctx: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async move {
            *self.accepting.lock().unwrap() = Some(self.readiness.is_ready());
            Ok(())
        })
    }
}

struct FailingDrain;

impl Plugin for FailingDrain {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.require::<ObservingDrain>();
    }

    fn drain<'a>(&'a mut self, _ctx: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async { Err(PluginError::message("transport drain timed out")) })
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
    fn begin_drain<'a>(&'a mut self, ctx: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async move {
            self.0.lock().unwrap().push(ctx.stop_token().is_cancelled());
            Ok(())
        })
    }

    fn drain<'a>(&'a mut self, ctx: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async move {
            self.0.lock().unwrap().push(ctx.stop_token().is_cancelled());
            Ok(())
        })
    }

    fn shutdown<'a>(&'a mut self, ctx: PluginShutdown) -> PluginFuture<'a> {
        Box::pin(async move {
            self.0.lock().unwrap().push(ctx.stop_token().is_cancelled());
            ctx.stop_token().cancelled().await;
            Ok(())
        })
    }
}

/// 没有 service task 的 plugin 在 request_stop 时没有 receiver，之后发给 hook 的 token 仍须已取消。
#[tokio::test]
async fn hooks_of_a_plugin_without_services_see_a_cancelled_stop_token() {
    let observed = Arc::new(Mutex::new(Vec::new()));
    let mut manager = PluginManager::new();
    manager.register(StopObserver(observed.clone())).unwrap();
    manager.boot().await.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), manager.shutdown())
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
    fn begin_drain<'a>(&'a mut self, ctx: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async move {
            self.0.lock().unwrap().push(ctx.remaining());
            Ok(())
        })
    }

    fn drain<'a>(&'a mut self, ctx: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async move {
            self.0.lock().unwrap().push(ctx.remaining());
            Ok(())
        })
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
