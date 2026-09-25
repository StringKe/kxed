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

/// transport 排在能力 plugin 之后被 drain，只有整轮 begin_drain 先于第一个 drain 完成，
/// 实体 deactivate 才还有可写的连接可用。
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
