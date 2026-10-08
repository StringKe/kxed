use crate::plugin::{LifecyclePhase, PluginLifecycle, PluginReadiness};
use crate::runtime::{Runtime, RuntimeOwner};
use crate::{plugin, AppCtx, ConfigError, ConfigRepository, ConfigSection, Result};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Instant;

const FABRIC_FAILURE_SOURCE: &str = "fabric";

pub struct Running {
    pub http: SocketAddr,
    pub ws: Option<SocketAddr>,
    pub management: Option<SocketAddr>,
    pub(super) tcp: BTreeMap<String, SocketAddr>,
    pub(super) udp: BTreeMap<String, SocketAddr>,
    pub(super) app: AppCtx,
    pub(super) runtime: Arc<Runtime>,
    pub(super) owner: Option<RuntimeOwner>,
}

impl Running {
    pub fn http_addr(&self) -> SocketAddr {
        self.http
    }

    pub fn ws_addr(&self) -> Option<SocketAddr> {
        self.ws
    }

    /// `App::tcp(name, ..)` 实际绑定的地址；公开连接关闭或没有这个名字时为 `None`。
    pub fn tcp_addr(&self, name: &str) -> Option<SocketAddr> {
        self.tcp.get(name).copied()
    }

    /// `App::udp(name, ..)` 实际绑定的地址；公开连接关闭或没有这个名字时为 `None`。
    pub fn udp_addr(&self, name: &str) -> Option<SocketAddr> {
        self.udp.get(name).copied()
    }

    pub fn management_addr(&self) -> Option<SocketAddr> {
        self.management
    }

    /// 没有 request scope 的应用上下文，与后台任务拿到的相同。
    pub fn app(&self) -> &AppCtx {
        &self.app
    }

    pub fn state<T>(&self) -> Option<Arc<T>>
    where
        T: Send + Sync + 'static,
    {
        self.runtime.plugin_state.get::<T>()
    }

    pub fn config<T>(&self) -> std::result::Result<Arc<T>, ConfigError>
    where
        T: ConfigSection,
    {
        let repository = self
            .state::<ConfigRepository>()
            .ok_or(ConfigError::Unavailable)?;
        repository.section::<T>()
    }

    pub fn lifecycle_phase(&self) -> LifecyclePhase {
        self.runtime
            .plugin_lifecycle
            .as_ref()
            .map(PluginLifecycle::phase)
            .unwrap_or(LifecyclePhase::Ready)
    }

    pub fn plugin_statuses(&self) -> Vec<plugin::PluginStatus> {
        self.runtime
            .plugin_readiness
            .as_ref()
            .map(PluginReadiness::statuses)
            .unwrap_or_default()
    }

    /// 任一 plugin 进入终局失败（`PluginHealth::fail`，drain 之外）或 Fabric 自有 task 失败时完成，
    /// 返回失败来源与原因；Fabric 的来源记为 `fabric`。两者都让 `/readyz` 永久 503，进程只能退出重启。
    pub async fn terminal_failure(&self) -> Vec<(&'static str, Vec<String>)> {
        let plugins = async {
            let Some(readiness) = self.runtime.plugin_readiness.clone() else {
                return std::future::pending().await;
            };
            readiness.terminal_failure().await;
            readiness.failures()
        };
        let fabric = &self.runtime.fabric;
        tokio::select! {
            failures = plugins => failures,
            () = fabric.task_failure() => vec![(FABRIC_FAILURE_SOURCE, fabric.task_failures())],
        }
    }

    /// 把 Fabric 活节点数高水位复位到当前规模并返回复位后的值。对端优雅退出时高水位自动下降；
    /// crash 缩容后调用它，`kxed_fabric_placement_quorum_undersized` 才按新规模判定。
    pub fn reset_fabric_peak_live_nodes(&self) -> u64 {
        self.runtime.fabric.reset_peak_live_nodes()
    }

    pub async fn shutdown(mut self) -> Result<()> {
        let mut owner = self
            .owner
            .take()
            .ok_or("runtime lifecycle is unavailable")?;
        owner.begin_shutdown();
        // 只停准入：连接的收口信号由 TransportPlugin::drain 发，在此之前各 plugin 的
        // begin_drain 还要往已建连接写最后一帧。
        self.runtime.stop_admission();
        owner.disarm_drop_spawn();
        let runtime = self.runtime.clone();
        let started = Instant::now();
        let result = match tokio::spawn(async move { owner.shutdown(runtime).await }).await {
            Ok(result) => result,
            Err(error) => Err(format!("runtime shutdown task failed: {error}").into()),
        };
        tracing::info!(
            target: "kxed::plugin",
            elapsed = ?started.elapsed(),
            outcome = if result.is_ok() { "ok" } else { "error" },
            "runtime shutdown finished"
        );
        result
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let Some(owner) = self.owner.as_mut() else {
            return;
        };
        self.runtime.stop_admission();
        owner.begin_shutdown();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let mut owner = self.owner.take().expect("runtime owner is available");
            owner.disarm_drop_spawn();
            let runtime = self.runtime.clone();
            handle.spawn(async move {
                if let Err(error) = owner.shutdown(runtime).await {
                    tracing::error!(error = %error, "runtime shutdown failed");
                }
            });
        } else {
            drop(self.owner.take());
        }
    }
}
