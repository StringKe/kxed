use crate::config::{fred_error, redis_error};
use crate::connections::{
    abort_and_join, abort_on_shutdown, await_connected, close_pool, with_attached, ConnectionTasks,
    Reclaimed, STARTUP,
};
use crate::health::{probe, HealthWatch, ProbeClient};
use crate::RedisConfig;
use fred::clients::Pool;
use fred::interfaces::EventInterface;
use fred::prelude::{ClientLike, Config};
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

pub struct RedisCapability;

impl PluginCapability for RedisCapability {}

#[derive(Default)]
pub struct RedisPlugin {
    pool: Option<Arc<Pool>>,
    /// start 时解析并加载过根证书的 Fred `Config`，ready 的探测 client 复用它，不再读盘。
    client: Option<Config>,
    // WHY: Pool::connect() 只返回聚合 task，abort 它等于 detach 每个 client 自己的 router task
    connections: ConnectionTasks,
}

impl RedisPlugin {
    pub fn new() -> Self {
        Self::default()
    }

    /// 本 App 启动后是否会有 `RedisPool`：注册了本 plugin 且 `redis.url` 非空。按 `auto` 选后端的
    /// plugin 在预检与 start 里都用它判定，start 时再按它取池，两边不会落在不同后端。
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

    /// `redis.url` 为空时不连接、不提供 `RedisPool`：按 `auto` 选择后端的 plugin 据此落到进程内实现。
    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<RedisConfig>()?;
        if !config.is_configured() {
            return Ok(());
        }
        let deadline = Instant::now() + config.startup_timeout;
        let client = config.client_config().await?;
        let pool = config.build_pool(client.clone())?;
        self.client = Some(client);
        // WHY: handle 立即交给 self，start 在等待连接时被取消也会由 shutdown 或 Drop 收回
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
        match ctx.provide(pool) {
            Ok(pool) => {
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
        let limit = ctx.slice(CLOSE_FRACTION, CLOSE_FLOOR);
        match self.pool.take() {
            // WHY: 重连中的 router 错过 QUIT 的 close 广播且不读命令队列，等它只会耗尽期限，直接 abort
            Some(pool) if pool.clients().iter().all(|client| client.is_connected()) => {
                close_pool(pool.quit(), tasks, limit).await
            }
            _ => abort_on_shutdown(tasks).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::RedisPlugin;
    use crate::connections::{
        abort_on_shutdown, await_connected, close_pool, connect_single, ConnectionTasks, PROBE,
        STARTUP,
    };
    use fred::types::ConnectHandle;
    use kxed_core::plugin::PluginError;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    struct DropSignal(Arc<AtomicBool>);

    impl Drop for DropSignal {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }

    async fn pending_task(dropped: &Arc<AtomicBool>) -> ConnectHandle {
        let signal = DropSignal(dropped.clone());
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(async move {
            let _signal = signal;
            let _ = started_tx.send(());
            std::future::pending::<Result<(), fred::error::Error>>().await
        });
        started_rx.await.unwrap();
        task
    }

    async fn panicked_task() -> ConnectHandle {
        let task: ConnectHandle = tokio::spawn(async { panic!("router task crashed") });
        while !task.is_finished() {
            tokio::task::yield_now().await;
        }
        task
    }

    fn primary_and_attached(error: PluginError) -> (Box<PluginError>, Vec<PluginError>) {
        match error {
            PluginError::Rollback { primary, errors } => (primary, errors),
            other => panic!("expected every task outcome to be kept, got only {other}"),
        }
    }

    /// 外层期限在 quit 之后的逐个 join 处丢弃关闭 future：尚未 join 的 router task 也必须被 abort。
    #[tokio::test]
    async fn a_close_dropped_mid_join_still_aborts_every_connection_task() {
        let first = Arc::new(AtomicBool::new(false));
        let second = Arc::new(AtomicBool::new(false));
        let tasks = vec![pending_task(&first).await, pending_task(&second).await];
        let close = close_pool(async { Ok(()) }, tasks, Duration::from_secs(10));
        assert!(tokio::time::timeout(Duration::from_millis(50), close)
            .await
            .is_err());
        tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
            while !(first.load(Ordering::Acquire) && second.load(Ordering::Acquire)) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("a connection task outlived the dropped close");
    }

    #[tokio::test]
    async fn emergency_drop_aborts_every_client_connection_task() {
        let first = Arc::new(AtomicBool::new(false));
        let second = Arc::new(AtomicBool::new(false));
        let connections = ConnectionTasks::default();
        connections.hold(vec![
            pending_task(&first).await,
            pending_task(&second).await,
        ]);
        drop(RedisPlugin {
            pool: None,
            client: None,
            connections,
        });

        tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
            while !(first.load(Ordering::Acquire) && second.load(Ordering::Acquire)) {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
    }

    /// router task 在订阅前就以拒绝连接结束：start 不等满 startup timeout，首因是 Fred 的原始错误。
    #[tokio::test]
    async fn a_router_failure_before_subscription_is_the_prompt_start_cause() {
        let aborted = Arc::new(AtomicBool::new(false));
        let refused = tokio::spawn(async {
            Err::<(), _>(fred::error::Error::new(
                fred::error::ErrorKind::IO,
                "Connection refused (os error 61)",
            ))
        });
        while !refused.is_finished() {
            tokio::task::yield_now().await;
        }
        let mut plugin = RedisPlugin::new();
        plugin
            .connections
            .hold(vec![pending_task(&aborted).await, refused]);

        let never_notified = std::future::pending::<Result<(), fred::error::Error>>();
        let outcome = tokio::time::timeout(
            Duration::from_secs(2),
            await_connected(
                &plugin.connections,
                never_notified,
                Duration::from_secs(30),
                &STARTUP,
            ),
        )
        .await
        .expect("an exited router task must end the wait before the startup timeout");
        let primary = outcome.unwrap_err();
        let message = plugin.abandon_start(primary, false).await.to_string();
        assert!(
            message.starts_with("redis connection failed: "),
            "{message}"
        );
        assert!(message.contains("refused"), "{message}");
        assert!(aborted.load(Ordering::Acquire), "the live task is aborted");
    }

    /// 探测连接的 router task 在订阅前失败：ready 不等满 startup timeout，首因是 Fred 的原始错误。
    #[tokio::test]
    async fn a_probe_router_failure_is_the_prompt_ready_cause() {
        let refused = tokio::spawn(async {
            Err::<(), _>(fred::error::Error::new(
                fred::error::ErrorKind::IO,
                "Connection refused (os error 61)",
            ))
        });
        let never_notified = std::future::pending::<Result<(), fred::error::Error>>();
        let outcome = tokio::time::timeout(
            Duration::from_secs(2),
            connect_single(refused, never_notified, Duration::from_secs(30), &PROBE),
        )
        .await
        .expect("an exited probe task must end the wait before the startup timeout");
        let message = outcome.expect_err("the probe must fail").to_string();
        assert!(
            message.starts_with("redis health check failed: "),
            "{message}"
        );
        assert!(message.contains("refused"), "{message}");
    }

    /// QUIT 期限内完成不了或失败时 abort 即完成停机，只有 task panic 才是错误。
    #[tokio::test]
    async fn a_quit_that_cannot_finish_aborts_and_reports_only_panics() {
        let aborted = Arc::new(AtomicBool::new(false));
        let unanswered = std::future::pending::<Result<(), fred::error::Error>>();
        let tasks = vec![pending_task(&aborted).await];
        close_pool(unanswered, tasks, Duration::from_millis(20))
            .await
            .unwrap();
        assert!(aborted.load(Ordering::Acquire), "the live task is aborted");
        let failed = fred::error::Error::new(fred::error::ErrorKind::Timeout, "quit timed out");
        let tasks = vec![panicked_task().await];
        let error = close_pool(async { Err(failed) }, tasks, Duration::from_secs(1))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("panicked"), "{error}");
    }

    #[tokio::test]
    async fn an_abort_shutdown_reports_every_panicked_connection_task() {
        let aborted = Arc::new(AtomicBool::new(false));
        let tasks = vec![
            pending_task(&aborted).await,
            panicked_task().await,
            panicked_task().await,
        ];
        let error = abort_on_shutdown(tasks).await.unwrap_err();
        let (primary, errors) = primary_and_attached(error);
        assert!(primary.to_string().contains("panicked"), "{primary}");
        assert_eq!(errors.len(), 1);
        assert!(errors[0].to_string().contains("panicked"), "{}", errors[0]);
        assert!(aborted.load(Ordering::Acquire), "the live task is aborted");
    }

    #[tokio::test]
    async fn a_successful_quit_reports_every_panicked_connection_task() {
        let quit = std::future::ready(Ok::<(), fred::error::Error>(()));
        let tasks = vec![panicked_task().await, panicked_task().await];
        let error = close_pool(quit, tasks, Duration::from_secs(1))
            .await
            .unwrap_err();
        let (primary, errors) = primary_and_attached(error);
        assert!(primary.to_string().contains("panicked"), "{primary}");
        assert_eq!(errors.len(), 1);
        assert!(errors[0].to_string().contains("panicked"), "{}", errors[0]);
    }
}
