use super::cli::builtin::BuiltinOutcome;
use super::cli::exit;
use super::start::{Startup, aborted_startup, spawn_startup};
use super::supervised::or_force_exit;
use super::{App, Running};
use crate::plugin::PluginManager;
use crate::server::ShutdownSignals;
use crate::{AppCtx, AppErr};
use kxed_core::command::{CommandProcess, Output};
use kxed_core::{ConfigError, ConfigLoader};
use std::error::Error;
use std::future::Future;
use std::net::{Ipv4Addr, SocketAddr};
use tokio::sync::oneshot;

const LOOPBACK_ANY_PORT: &str = "127.0.0.1:0";

/// 命令进程与服务进程读同一份部署配置时必须改写的键：关掉 Task 执行、Cron 扫描、Resident 承载与公开连接。
const DISABLED: [&str; 4] = [
    "tasks.execution.enabled",
    "tasks.scheduling.enabled",
    "residents.hosting.enabled",
    "server.public.enabled",
];

/// 不加入集群：Fabric bind 清空后只在回环的内核分配端口监听，HTTP 同样只开在回环；
/// 空串还表示不开运维端口、不写服务进程的地址文件。
const ISOLATED: [(&str, &str); 8] = [
    ("fabric.seeds", ""),
    ("fabric.discovery.mode", "none"),
    ("fabric.membership.backend", "chitchat"),
    ("fabric.cluster.bind", ""),
    ("fabric.gossip.bind", ""),
    ("server.http.bind", LOOPBACK_ANY_PORT),
    ("server.management.bind", ""),
    ("server.addr_file", ""),
];

/// 部署配置里的集群身份一并拿掉：没有 PSK、seeds 与显式 bind 时 Fabric 用进程内随机 key，同机持集群 PSK 的进程连不进来。
/// advertise、`pod_ip` 与 `advertise_cidr` 留着会让回环以外的端点要求 PSK，命令进程反而起不来。这几个键空串不算未设，写成 null。
const UNSET: [&str; 6] = [
    "fabric.psk",
    "fabric.psk_accept",
    "fabric.cluster.advertise",
    "fabric.gossip.advertise",
    "fabric.pod_ip",
    "fabric.advertise_cidr",
];

/// seeds 为空时 quorum 只能是 1，部署配置里的 `expected_nodes` 与显式 `quorum` 要一起改成单进程。
const SINGLE_NODE: [&str; 2] = ["fabric.placement.expected_nodes", "fabric.placement.quorum"];

/// 命令进程的部署配置按多进程写（见 [`kxed_runtime::fabric::configures_cluster`]）；命令进程自己不加入集群，只能在改写配置之前记下这一点，`down` 与 `up` 据此拒绝只有本机读得到的维护文件。
pub(crate) struct ClusteredDeployment;

impl App {
    /// 把这个 App 改写成命令进程：不领取 Task、不扫描 Cron、不承载 Resident、不开公开连接、不加入集群，`App::cron` 不排程，plugin 经 [`CommandProcess::is_active`] 跳过会改动共享状态的后台工作。
    pub(crate) fn boot_command(&mut self) -> Result<(), ConfigError> {
        let loader = self.config_loader.take().unwrap_or_default();
        let clustered = kxed_runtime::fabric::configures_cluster(&loader.clone().load()?)?;
        self.config_loader = Some(command_loader(loader)?);
        if clustered {
            self.provided.push(Box::new(|plugins: &mut PluginManager| {
                plugins.provide_framework_state(ClusteredDeployment)
            }));
        }
        self.http_addr = Some(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)));
        self.ws_addr = None;
        self.management_addr = None;
        self.fabric_discoveries.clear();
        self.fabric_membership = None;
        // 计划按名字对账：命令进程排程会用它的声明替换服务进程正在用的同名计划。
        self.crons.clear_entries();
        self.is_command_process = true;
        self.provided.push(Box::new(|plugins: &mut PluginManager| {
            plugins.provide_framework_state(CommandProcess)
        }));
        Ok(())
    }

    /// 启动档命令：改写为命令进程后启动全部 plugin，在启动后的上下文上执行 `body`，再停机。
    /// 启动或执行期间收到 SIGINT/SIGTERM 时停机并以 130 结束；`body` panic 以 70 结束。
    pub(crate) async fn run_booted<F, Fut>(
        self,
        name: &str,
        body: F,
    ) -> Result<BuiltinOutcome, AppErr>
    where
        F: FnOnce(AppCtx) -> Fut,
        Fut: Future<Output = Result<Output, AppErr>>,
    {
        let body = |running: &Running| {
            let context = running.app.clone();
            async move { body(context).await.map(BuiltinOutcome::ok) }
        };
        self.run_booted_with(name, |_| None, body).await
    }

    /// `run_booted` 的一般形式：`body` 读启动后的 [`Running`]；非配置类的启动失败先交给 `startup_failed`，它给出结果时命令以这个结果结束（`doctor` 据此把连不上依赖的 plugin 列成一行），否则按启动失败退出。
    pub(crate) async fn run_booted_with<S, F, Fut>(
        self,
        name: &str,
        startup_failed: S,
        body: F,
    ) -> Result<BuiltinOutcome, AppErr>
    where
        S: FnOnce(&(dyn Error + 'static)) -> Option<BuiltinOutcome>,
        F: FnOnce(&Running) -> Fut,
        Fut: Future<Output = Result<BuiltinOutcome, AppErr>>,
    {
        Box::pin(self.run_booted_inner(name, startup_failed, body)).await
    }

    async fn run_booted_inner<S, F, Fut>(
        mut self,
        name: &str,
        startup_failed: S,
        body: F,
    ) -> Result<BuiltinOutcome, AppErr>
    where
        S: FnOnce(&(dyn Error + 'static)) -> Option<BuiltinOutcome>,
        F: FnOnce(&Running) -> Fut,
        Fut: Future<Output = Result<BuiltinOutcome, AppErr>>,
    {
        self.boot_command().map_err(exit::config_failure)?;
        let mut signals = ShutdownSignals::register().map_err(exit::failure)?;
        let (abort, aborted) = oneshot::channel();
        let startup = spawn_startup(self, aborted);
        tokio::pin!(startup);
        let running = tokio::select! {
            started = &mut startup => match started {
                Ok(Startup::Ready(running)) => *running,
                Ok(Startup::Aborted(result)) => {
                    result.map_err(|error| exit::startup_failure(&*error))?;
                    return Err(exit::startup_failure(&*aborted_startup()));
                }
                Err(error) => {
                    tracing::error!(target: "kxed::plugin", error = %error, "startup failed");
                    if !exit::is_config_error(&*error)
                        && let Some(outcome) = startup_failed(&*error) {
                            return Ok(outcome);
                        }
                    return Err(exit::startup_failure(&*error));
                }
            },
            _ = signals.recv() => {
                drop(abort);
                if let Ok(Startup::Ready(running)) = or_force_exit(&mut signals, true, startup).await {
                    or_force_exit(&mut signals, true, running.shutdown()).await.map_err(exit::failure)?;
                }
                return Err(exit::interrupted());
            }
        };
        let outcome = tokio::select! {
            caught = kxed_core::catch_handler_panic(("command", String::from(name)), body(&running)) => Some(caught),
            _ = signals.recv() => None,
        };
        let interrupted = outcome.is_none();
        let stopped = or_force_exit(&mut signals, interrupted, running.shutdown()).await;
        let output = match outcome {
            None => Err(exit::interrupted()),
            Some(Err(caught)) => Err(exit::panicked(name, caught.location.as_deref())),
            Some(Ok(result)) => result,
        };
        match (output, stopped) {
            (Ok(outcome), Ok(())) => Ok(outcome),
            // 命令体可能已经改了共享状态：结果照常交给调用方，停机失败另报，运维才知道不能重跑。
            (Ok(mut outcome), Err(error)) => {
                if outcome.after.is_some() {
                    tracing::error!(%error, "command process shutdown failed");
                } else {
                    outcome.after = Some(exit::shutdown_after_success(name, error));
                }
                Ok(outcome)
            }
            (Err(error), stopped) => {
                if let Err(shutdown) = stopped {
                    tracing::error!(error = %shutdown, "command process shutdown failed");
                }
                Err(error)
            }
        }
    }
}

fn command_loader(mut loader: ConfigLoader) -> Result<ConfigLoader, ConfigError> {
    for key in DISABLED {
        loader = loader.with_override(key, false)?;
    }
    for (key, value) in ISOLATED {
        loader = loader.with_override(key, value)?;
    }
    for key in UNSET {
        loader = loader.with_override(key, None::<String>)?;
    }
    for key in SINGLE_NODE {
        loader = loader.with_override(key, 1)?;
    }
    Ok(loader)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed_runtime::fabric::{
        FabricDiscoveryMode, FabricMembershipBackend, FabricSettings, NodeId, StaticMembership,
        StaticPeerDiscovery,
    };
    use std::sync::Arc;

    #[test]
    fn boot_command_clears_custom_fabric_hooks_and_resets_membership_backend() {
        let loader = ConfigLoader::testing()
            .with_override("fabric.seeds", ["127.0.0.1:7911"])
            .unwrap()
            .with_override("fabric.discovery.mode", "seeds")
            .unwrap()
            .with_override("fabric.membership.backend", "static")
            .unwrap()
            .with_override("fabric.placement.expected_nodes", 3)
            .unwrap();
        let mut app = App::new()
            .config(loader)
            .fabric_discovery(Arc::new(StaticPeerDiscovery::new([])))
            .fabric_membership(Arc::new(StaticMembership::new(NodeId(1), [])));
        app.boot_command().unwrap();
        assert!(app.fabric_discoveries.is_empty());
        assert!(app.fabric_membership.is_none());
        let repo = app.config_loader.unwrap().load().unwrap();
        let fabric = FabricSettings::from_repository(&repo).unwrap();
        assert!(!fabric.starts_clustered());
        assert_eq!(fabric.discovery_mode, FabricDiscoveryMode::None);
        assert_eq!(fabric.membership_backend, FabricMembershipBackend::Chitchat);
        assert!(fabric.seeds.is_empty());
        assert_eq!(fabric.placement_quorum, 1);
    }
}
