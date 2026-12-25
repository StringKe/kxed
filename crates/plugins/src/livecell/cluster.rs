//! forward 与 recovery 的装配。
//! `auto` 跟随运行期 membership：seeds 为空的进程可能在运行期被其他节点当 seed 加入，转发器在 start 期建好并登记 owner 侧路由，首次观察到集群成员时接上归址、扇出与 recovery。
//! 激活前铸造的 page 不带 pinned tag，其他节点经 recovery 重挂。

use crate::livecell::assembly::spawn_attach_reaper;
use crate::livecell::config::{LivecellConfig, LivecellSwitchMode};
use crate::livecell::forward::{LivecellForward, ViewerCheck};
use crate::livecell::mesh::LivecellMesh;
use crate::livecell::socket::ForwardSlot;
use crate::livecell::{fanout, notify};
use kxed_core::command::CommandProcess;
use kxed_core::crypto::AppConfig;
use kxed_core::plugin::{AppState, PluginResult, PluginRun, PluginTasks};
use kxed_core::{ProcessRole, ProcessTopology};
use kxed_livecell::{Layout, LivecellRuntime};
use std::sync::Arc;

pub(crate) struct ClusterInputs<'a> {
    pub runtime: &'a Arc<LivecellRuntime>,
    pub layout: &'a Layout,
    pub mesh: Arc<dyn LivecellMesh>,
    pub section: &'a LivecellConfig,
    pub slot: Arc<ForwardSlot>,
    pub tasks: &'a PluginTasks,
}

/// 命令进程不接公开连接、不加入集群，没有 page 会被转发进来：服务进程配置里显式的 `true` 在这里按 `false` 处理，否则同一份部署配置下全部启动档命令都停在 fail-closed 上。
pub(crate) fn forward_mode(section: &LivecellConfig, state: &AppState) -> LivecellSwitchMode {
    if CommandProcess::is_active(state) {
        LivecellSwitchMode::Off
    } else {
        section.forward().enabled
    }
}

/// 判定 `livecell.recovery = "auto"` 是否应在启动期立即激活。
/// Fabric 集群已配置、拓扑已标记多进程（`server.multi_process = true` 或集群），或进程为 `web` 角色时立即开启。
pub(crate) fn should_enable_auto_recovery(ctx: &PluginRun, configured: bool) -> bool {
    if CommandProcess::is_active(&ctx.app_state()) {
        return false;
    }
    let topology_multi_process = ctx
        .app_state()
        .get::<ProcessTopology>()
        .is_some_and(|topology| topology.is_multi_process());
    configured || topology_multi_process || ctx.process_role() == ProcessRole::Web
}

fn install_recovery_keys(
    ctx: &PluginRun,
    runtime: &LivecellRuntime,
    recovery_mode: LivecellSwitchMode,
    auto_recovery: bool,
    configured: bool,
) -> PluginResult<bool> {
    if recovery_mode == LivecellSwitchMode::Off {
        return Ok(false);
    }
    let app = ctx.config::<AppConfig>()?;
    let keys: Vec<[u8; 32]> = app
        .keys()
        .map(|key| {
            let mut secret = [0; 32];
            key.derive("Livecell form recovery", &mut secret);
            secret
        })
        .collect();
    if keys.is_empty() {
        if auto_recovery {
            warn_missing_recovery_key(ctx.process_role(), configured);
        }
        return Ok(false);
    }
    runtime.set_recovery_keys(keys)?;
    Ok(true)
}

fn warn_missing_recovery_key(role: ProcessRole, configured: bool) {
    tracing::warn!(
        target: "kxed::livecell",
        role = %role,
        clustered = configured,
        "livecell recovery is active without a shared app.key: each process generates an ephemeral random recovery key so cross-node recovery_proof verification will fail; configure a consistent app.key across all instances"
    );
}

pub(crate) fn assemble(ctx: &PluginRun, inputs: ClusterInputs<'_>) -> PluginResult {
    let ClusterInputs {
        runtime,
        layout,
        mesh,
        section,
        slot,
        tasks,
    } = inputs;
    let configured = mesh.is_cluster_configured();
    let forward_mode = forward_mode(section, &ctx.app_state());
    let recovery_mode = section.recovery().enabled;
    let auto_recovery = should_enable_auto_recovery(ctx, configured);
    let has_shared_key =
        install_recovery_keys(ctx, runtime, recovery_mode, auto_recovery, configured)?;
    runtime.set_recovery_enabled(recovery_mode.resolve(auto_recovery));
    let recovery_pending = recovery_mode == LivecellSwitchMode::Auto && !auto_recovery;
    let builds = forward_mode
        .should_build_forward(mesh.accepts_public_connections())
        .map_err(|error| error.to_string())?;
    if !builds {
        // 不接公开连接的进程不铸造 token，不建转发器是正确配置，不报这条错误。
        if mesh.accepts_public_connections() {
            fanout::spawn_cluster_guard(ctx, mesh.clone())?;
        }
        return spawn_recovery(ctx, runtime, mesh, recovery_pending, has_shared_key);
    }
    let settings = section.forward();
    if configured && crate::livecell::hardening::proxy_undeclared(&ctx.app_state()) {
        tracing::warn!(
            target: "kxed::runtime",
            category = "security",
            "Livecell forward admission is rate-limited per source, and the source is the connection peer because SecurityPlugin is not registered or security.trusted_proxy.policy is unset: behind a reverse proxy on this host every anonymous visitor shares the proxy IP and one forward.source_requests_per_second budget; register SecurityPlugin and set security.trusted_proxy.policy to \"forwarded_headers\" (with security.trusted_proxy.cidrs for multi-hop proxies) or to \"peer\" when clients connect directly"
        );
    }
    let forwarder = LivecellForward::new(
        mesh.clone(),
        runtime.clone(),
        layout.clone(),
        settings.gone_grace,
        settings.timeout,
        settings.stream_window,
        settings.stream_budget_bytes,
        settings.max_in_flight,
        settings.source_requests_per_second,
        Arc::new(ViewerCheck::from_state(&ctx.app_state())),
        settings.max_channels,
        settings.max_attachments,
        settings.connection_idle_timeout,
    );
    forwarder.install_commands(tasks.clone());
    let inbound = forwarder.inbound();
    let forwarder: Arc<LivecellForward> = ctx.provide(forwarder)?;
    fanout::spawn_relay_ingress(ctx, forwarder.clone())?;
    ctx.provide(inbound)?;
    spawn_attach_reaper(
        ctx,
        forwarder.attachments(),
        settings.connection_idle_timeout,
    )?;
    let immediate = forward_mode == LivecellSwitchMode::On || configured;
    let activation = Activation {
        runtime: runtime.clone(),
        forwarder,
        slot,
        mesh: mesh.clone(),
        recovery: recovery_pending && !immediate,
        has_shared_key,
        role: ctx.process_role(),
    };
    if !immediate {
        return spawn_activation(ctx, mesh, move || activation.run());
    }
    activation.run();
    spawn_recovery(ctx, runtime, mesh, recovery_pending, has_shared_key)
}

/// forward 不随 membership 激活时，`auto` 的 recovery 单独等首次观察到集群成员。
fn spawn_recovery(
    ctx: &PluginRun,
    runtime: &Arc<LivecellRuntime>,
    mesh: Arc<dyn LivecellMesh>,
    pending: bool,
    has_shared_key: bool,
) -> PluginResult {
    if !pending {
        return Ok(());
    }
    let runtime = runtime.clone();
    let role = ctx.process_role();
    spawn_activation(ctx, mesh, move || {
        if !has_shared_key {
            warn_missing_recovery_key(role, false);
        }
        runtime.set_recovery_enabled(true);
    })
}

struct Activation {
    runtime: Arc<LivecellRuntime>,
    forwarder: Arc<LivecellForward>,
    slot: Arc<ForwardSlot>,
    mesh: Arc<dyn LivecellMesh>,
    /// `auto` 的 recovery 随这次激活一起打开。
    recovery: bool,
    has_shared_key: bool,
    role: ProcessRole,
}

impl Activation {
    /// 归址先于 slot：slot 一旦可见，请求就按 pinned tag 判定归属。
    fn run(self) {
        let forwarder = &self.forwarder;
        self.runtime.set_addressing(forwarder.addressing());
        let relay = fanout::relay_closure(
            self.mesh.clone(),
            forwarder.stage(),
            forwarder.metrics(),
            forwarder.epoch(),
            forwarder.sequencer(),
        );
        let relay = relay
            .with_publish(crate::livecell::forward::publish_relay(
                self.mesh.clone(),
                forwarder.metrics(),
                forwarder.epoch(),
            ))
            .with_notify(notify::notify_relay(
                self.mesh.clone(),
                forwarder.metrics(),
                forwarder.epoch(),
            ))
            .with_sessions(notify::ForwardedSessions::new(forwarder.clone()));
        self.runtime.set_cluster_relay(relay);
        if self.recovery {
            if !self.has_shared_key {
                warn_missing_recovery_key(self.role, false);
            }
            self.runtime.set_recovery_enabled(true);
        }
        self.slot.set(self.forwarder.clone());
        tracing::info!(
            target: "kxed::livecell",
            recovery = self.runtime.is_recovery_enabled(),
            "livecell forward is active: pages minted from now on carry this node's pinned tag"
        );
    }
}

/// 首次观察到集群成员时执行一次；service task 在 drain 之前返回会让 plugin health 失败，激活后与 membership 通道关闭后都等到停机才返回。
fn spawn_activation(
    ctx: &PluginRun,
    mesh: Arc<dyn LivecellMesh>,
    activate: impl FnOnce() + Send + 'static,
) -> PluginResult {
    let stop = ctx.stop_token();
    ctx.spawn("livecell-cluster-activation", async move {
        let mut membership = mesh.subscribe_membership();
        loop {
            if mesh.is_cluster_observed() {
                activate();
                break;
            }
            tokio::select! {
                _ = stop.cancelled() => return Ok(()),
                changed = membership.changed() => {
                    if changed.is_err() {
                        break;
                    }
                }
            }
        }
        stop.cancelled().await;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use crate::livecell::LivecellPlugin;
    use crate::livecell::warn_count::WarnCount;
    use kxed_core::crypto::AppKey;
    use kxed_core::testing::PluginHarness;
    use kxed_core::{ProcessRole, ProcessTopology};
    use kxed_livecell::LivecellRuntime;
    use serde_json::json;

    /// 不依赖 `livecell-fly` 特性时，`role = web` 同样自动启用 recovery 并装入从 `app.key` 派生的共享恢复密钥；缺 `app.key` 时输出告警。
    #[tokio::test]
    async fn web_role_auto_recovery_and_shared_key_work_without_fly_feature() {
        let key = AppKey::generate_base64().unwrap();
        let mut running = PluginHarness::new()
            .state(ProcessRole::Web)
            .config_override("app.key", key.as_str())
            .plugin(LivecellPlugin::new())
            .boot()
            .await
            .unwrap();
        let runtime = running.state::<LivecellRuntime>().unwrap();
        assert!(runtime.is_recovery_enabled());
        // 已从 app.key 装入恢复密钥，重复装入必须被 OnceLock 拒绝。
        assert!(runtime.set_recovery_keys(vec![[0; 32]]).is_err());
        running.shutdown().await.unwrap();

        let (warnings, guard) = WarnCount::install();
        let mut without_key = PluginHarness::new()
            .state(ProcessRole::Web)
            .plugin(LivecellPlugin::new())
            .boot()
            .await
            .unwrap();
        drop(guard);
        assert!(
            without_key
                .state::<LivecellRuntime>()
                .unwrap()
                .is_recovery_enabled()
        );
        assert!(
            warnings.joined().contains("app.key"),
            "{}",
            warnings.joined()
        );
        without_key.shutdown().await.unwrap();
    }

    /// `role = all` 但声明 `server.multi_process = true`（拓扑标记 multi_process）时，`auto` 同样自动启用 recovery，显式 `false` 仍可关闭。
    #[tokio::test]
    async fn multi_process_topology_in_all_role_auto_enables_recovery() {
        let key = AppKey::generate_base64().unwrap();
        let mut auto = PluginHarness::new()
            .state(ProcessRole::All)
            .topology(ProcessTopology::multi_process())
            .config_override("app.key", key.as_str())
            .plugin(LivecellPlugin::new())
            .boot()
            .await
            .unwrap();
        assert!(
            auto.state::<LivecellRuntime>()
                .unwrap()
                .is_recovery_enabled()
        );
        auto.shutdown().await.unwrap();

        let mut off = PluginHarness::new()
            .state(ProcessRole::All)
            .topology(ProcessTopology::multi_process())
            .config_override("app.key", key.as_str())
            .config_override("livecell.recovery", json!(false))
            .plugin(LivecellPlugin::new())
            .boot()
            .await
            .unwrap();
        assert!(
            !off.state::<LivecellRuntime>()
                .unwrap()
                .is_recovery_enabled()
        );
        off.shutdown().await.unwrap();
    }
}
