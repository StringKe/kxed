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
