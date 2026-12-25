mod connections;
pub(crate) mod health;
#[cfg(test)]
mod tests;

use crate::redis::RedisConfig;
use crate::redis::broadcast::BroadcastBus;
use crate::redis::config::{fred_error, redis_error};
use connections::{
    ConnectionTasks, Reclaimed, STARTUP, abort_and_join, abort_on_shutdown, await_connected,
    close_pool, with_attached,
};
use fred::clients::Pool;
use fred::interfaces::EventInterface;
use fred::prelude::{ClientLike, Config};
use health::{HealthWatch, ProbeClient, probe};
use kxed_core::plugin::HealthGate;
use kxed_core::plugin::{
    Plugin, PluginCapability, PluginDeclaration, PluginError, PluginResult, PluginRun, PluginStop,
    ProcessLocalProbe,
};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

/// QUIT 与 router join 只拿总窗口的一小段：期限共享给其后所有 plugin 的 shutdown。
const CLOSE_FRACTION: f32 = 0.1;
const CLOSE_FLOOR: Duration = Duration::from_millis(250);

/// 声明 Redis 连接池能力已注册的能力标记。
pub struct RedisCapability;

impl PluginCapability for RedisCapability {
    const HINT: Option<kxed_core::plugin::CapabilityHint> = Some(
        kxed_core::plugin::CapabilityHint::new("RedisPlugin::new()", "redis"),
    );
}

/// 管理有界 Fred Redis/Valkey 连接池与独立健康探测的插件。
#[derive(Default)]
pub struct RedisPlugin {
    pool: Option<Arc<Pool>>,
    /// `start` 阶段已加载根证书的客户端配置，供 `ready` 阶段探测连接直接复用。
    client: Option<Config>,
    // Pool::connect() 只返回聚合 task，abort 它等于 detach 每个 client 自己的 router task
    connections: ConnectionTasks,
}

impl RedisPlugin {
    /// 创建 [`RedisPlugin`] 实例。
    pub fn new() -> Self {
        Self::default()
    }

    /// 判定本应用启动后是否会提供 [`RedisPool`](crate::redis::RedisPool)（已注册本插件且 `redis.url` 非空），供预检与启动阶段一致选用后端。
    pub fn provides_pool(probe: &ProcessLocalProbe) -> PluginResult<bool> {
        Ok(probe.is_registered::<Self>() && probe.config::<RedisConfig>()?.is_configured())
    }

    /// 连接未确认时，已结束的 router task 带回的 Fred 错误比超时或退出信号更具体，取它作首因。
    async fn abandon_start(&mut self, primary: PluginError, connected: bool) -> PluginError {
        let Reclaimed { failure, errors } = abort_and_join(self.connections.take()).await;
        let primary = match failure {
            Some(failure) if !connected => fred_error(STARTUP.failed, &failure),
            _ => primary,
        };
        with_attached(primary, errors)
    }
}

impl Drop for RedisPlugin {
    fn drop(&mut self) {
        for task in self.connections.take() {
            task.abort();
        }
    }
}

impl Plugin for RedisPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.provide_capability::<RedisCapability>();
    }

    fn build(&mut self, ctx: &mut kxed_core::plugin::PluginBuild) -> PluginResult {
        ctx.register_trace_contributor(Arc::new(crate::redis::trace::RedisTraceContributor))
    }

    /// `redis.url` 为空时不建立连接也不提供连接池，仍注入本地降级 [`BroadcastBus`] 供 `AppCtx` 统一访问。
    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<RedisConfig>()?;
        let slug = app_slug(&ctx);
        if !config.is_configured() {
            let bus = BroadcastBus::local(slug).with_stop_token(ctx.stop_token());
            ctx.provide(bus)?;
            return Ok(());
        }
        let deadline = Instant::now() + config.startup_timeout;
        let client = config.client_config().await?;
        let pool = config.build_pool(client.clone())?;
        self.client = Some(client);
        // handle 立即交给 self，start 在等待连接时被取消也会由 shutdown 或 Drop 收回
        self.connections.hold(pool.connect_pool());
        let connected = await_connected(
            &self.connections,
            pool.wait_for_connect(),
            deadline.saturating_duration_since(Instant::now()),
            &STARTUP,
        )
        .await;
        if let Err(primary) = connected {
            return Err(self.abandon_start(primary, false).await);
        }
        let pool = match ctx.provide(pool) {
            Ok(pool) => pool,
            Err(primary) => return Err(self.abandon_start(primary, true).await),
        };
        let bus = BroadcastBus::from_pool((*pool).clone(), slug).with_stop_token(ctx.stop_token());
        match ctx.provide(bus) {
            Ok(_) => {
                self.pool = Some(pool);
                Ok(())
            }
            Err(primary) => Err(self.abandon_start(primary, true).await),
        }
    }

    async fn ready(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<RedisConfig>()?;
        if !config.is_configured() {
            return Ok(());
        }
        let client = self
            .client
            .clone()
            .ok_or_else(|| redis_error("redis plugin was not started"))?;
        let probe_client = ProbeClient::connect(&config, client).await?;
        probe(&probe_client, config.health_check_timeout).await?;
        let watch = HealthWatch {
            probe: probe_client,
            connections: self.connections.clone(),
            pool_errors: self
                .pool
                .iter()
                .flat_map(|pool| pool.clients())
                .map(|client| client.error_rx())
                .collect(),
            health: ctx.health(),
            stop: ctx.stop_token(),
            interval: config.health_check_interval,
            probe_timeout: config.health_check_timeout,
            gate: HealthGate::new(config.health_check_failure_threshold),
        };
        ctx.spawn("redis-health", watch.run())
    }

    async fn shutdown(&mut self, ctx: PluginStop) -> PluginResult {
        let tasks = self.connections.take();
        // 为 close_pool 超时后的 abort_on_shutdown 预留收尾余量，确保在 bounded_hook 期限前完成退出。
        let remaining = ctx.remaining();
        let abort_reserve = Duration::from_millis(100).min(remaining / 4);
        let limit = ctx
            .slice(CLOSE_FRACTION, CLOSE_FLOOR)
            .min(remaining.saturating_sub(abort_reserve));
        match self.pool.take() {
            // 重连中的 router 错过 QUIT 的 close 广播且不读命令队列，等它只会耗尽期限，直接 abort
            Some(pool) if pool.clients().iter().all(|client| client.is_connected()) => {
                close_pool(pool.quit(), tasks, limit).await
            }
            _ => abort_on_shutdown(tasks).await,
        }
    }
}

fn app_slug(ctx: &PluginRun) -> Option<String> {
    ctx.config::<kxed_core::crypto::AppConfig>()
        .ok()
        .and_then(|cfg| cfg.effective_slug())
}
