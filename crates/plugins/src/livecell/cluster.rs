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
#[cfg(feature = "livecell-fly")]
use kxed_core::crypto::AppConfig;
use kxed_core::plugin::{AppState, PluginResult, PluginRun, PluginTasks};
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
    #[cfg(feature = "livecell-fly")]
    if recovery_mode != LivecellSwitchMode::Off {
        let app = ctx.config::<AppConfig>()?;
        let keys = app.keys().map(|key| {
            let mut secret = [0; 32];
            key.derive("Livecell form recovery", &mut secret);
            secret
        });
        runtime.set_recovery_keys(keys.collect())?;
    }
    runtime.set_recovery_enabled(recovery_mode.resolve(configured));
    let recovery_pending = recovery_mode == LivecellSwitchMode::Auto && !configured;
    let builds = forward_mode
        .should_build_forward(mesh.accepts_public_connections())
        .map_err(|error| error.to_string())?;
    if !builds {
        // 不接公开连接的进程不铸造 token，不建转发器是正确配置，不报这条错误。
        if mesh.accepts_public_connections() {
            fanout::spawn_cluster_guard(ctx, mesh.clone())?;
        }
        return spawn_recovery(ctx, runtime, mesh, recovery_pending);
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
    };
    if !immediate {
        return spawn_activation(ctx, mesh, move || activation.run());
    }
    activation.run();
    spawn_recovery(ctx, runtime, mesh, recovery_pending)
}

/// forward 不随 membership 激活时，`auto` 的 recovery 单独等首次观察到集群成员。
fn spawn_recovery(
    ctx: &PluginRun,
    runtime: &Arc<LivecellRuntime>,
    mesh: Arc<dyn LivecellMesh>,
    pending: bool,
) -> PluginResult {
    if !pending {
        return Ok(());
    }
    let runtime = runtime.clone();
    spawn_activation(ctx, mesh, move || runtime.set_recovery_enabled(true))
}

struct Activation {
    runtime: Arc<LivecellRuntime>,
    forwarder: Arc<LivecellForward>,
    slot: Arc<ForwardSlot>,
    mesh: Arc<dyn LivecellMesh>,
    /// `auto` 的 recovery 随这次激活一起打开。
    recovery: bool,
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
