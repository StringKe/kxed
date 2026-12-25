use crate::plugin::{
    Plugin, PluginError, PluginManager, PluginPhase, PluginResult, PluginRun, ProcessLocalProbe,
};
use crate::{ConfigLoader, ProcessLocalSurface, ProcessLocalUse, ProcessTopology};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy)]
enum Verdict {
    Rejects,
    ProcessLocal,
}

struct Checked {
    verdict: Verdict,
    started: Arc<AtomicBool>,
}

impl Plugin for Checked {
    fn check_config(&self, _probe: &ProcessLocalProbe) -> PluginResult {
        match self.verdict {
            Verdict::Rejects => Err("orders.limit must be at least 1".into()),
            Verdict::ProcessLocal => Ok(()),
        }
    }

    fn process_local_surfaces(
        &self,
        _probe: &ProcessLocalProbe,
    ) -> PluginResult<Vec<ProcessLocalUse>> {
        Ok(match self.verdict {
            Verdict::Rejects => Vec::new(),
            Verdict::ProcessLocal => vec![ProcessLocalUse::new(
                ProcessLocalSurface::RateLimit,
                "the plugin counts per process",
            )],
        })
    }

    async fn start(&mut self, _ctx: PluginRun) -> PluginResult {
        self.started.store(true, Ordering::SeqCst);
        Ok(())
    }
}

async fn boot(verdict: Verdict, topology: ProcessTopology) -> (Result<(), PluginError>, bool) {
    let started = Arc::new(AtomicBool::new(false));
    let mut manager = PluginManager::new();
    let repository = ConfigLoader::testing().load().unwrap();
    manager.provide_framework_state(repository).unwrap();
    manager.provide_framework_state(topology).unwrap();
    let plugin = Checked {
        verdict,
        started: started.clone(),
    };
    manager.register(plugin).unwrap();
    let booted = manager.boot().await;
    if booted.is_ok() {
        manager.shutdown().await.unwrap();
    }
    (booted, started.load(Ordering::SeqCst))
}

/// plugin 自己不调用 `check_config`、也不标类别：框架在 build 之前判定，文案不变，类别是配置错误，`start` 没有运行。
#[tokio::test]
async fn a_rejected_check_config_fails_the_boot_as_a_configuration_error_before_start() {
    let (booted, started) = boot(Verdict::Rejects, ProcessTopology::single_process()).await;
    let error = booted.unwrap_err();
    assert!(
        matches!(
            error,
            PluginError::Lifecycle {
                phase: PluginPhase::Build,
                ..
            }
        ),
        "{error}"
    );
    assert!(error.is_configuration(), "{error}");
    assert!(
        error
            .to_string()
            .contains("orders.limit must be at least 1")
    );
    assert!(!started);
}

/// 进程内实现面与预检同一判定：启动时已在集群里且没有被承认时是配置错误，单进程照常启动。
#[tokio::test]
async fn an_unacknowledged_process_local_surface_fails_the_boot_only_in_a_cluster() {
    let (booted, started) = boot(Verdict::ProcessLocal, ProcessTopology::cluster()).await;
    let error = booted.unwrap_err();
    assert!(error.is_configuration(), "{error}");
    assert!(error.to_string().contains("counts per process"), "{error}");
    assert!(!started);

    let (booted, started) = boot(Verdict::ProcessLocal, ProcessTopology::single_process()).await;
    booted.unwrap();
    assert!(started);
}

/// 没有注入配置仓库的自建 host 按只有缺省值的配置判定：拒绝缺省值的 `check_config` 让 build 以配置错误失败，接受时照常启动。
#[tokio::test]
async fn a_root_without_a_config_repository_checks_the_defaults() {
    for verdict in [Verdict::Rejects, Verdict::ProcessLocal] {
        let started = Arc::new(AtomicBool::new(false));
        let mut manager = PluginManager::new();
        let plugin = Checked {
            verdict,
            started: started.clone(),
        };
        manager.register(plugin).unwrap();
        let booted = manager.boot().await;
        match verdict {
            Verdict::Rejects => {
                let error = booted.unwrap_err();
                assert!(
                    matches!(
                        error,
                        PluginError::Lifecycle {
                            phase: PluginPhase::Build,
                            ..
                        }
                    ),
                    "{error}"
                );
                assert!(error.is_configuration(), "{error}");
                assert!(!started.load(Ordering::SeqCst));
            }
            Verdict::ProcessLocal => {
                booted.unwrap();
                assert!(started.load(Ordering::SeqCst));
                manager.shutdown().await.unwrap();
            }
        }
    }
}
