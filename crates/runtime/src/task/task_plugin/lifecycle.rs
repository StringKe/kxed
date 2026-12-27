use super::TaskPlugin;
use super::budget::{RESIDUAL_DRAIN_FLOOR, RESIDUAL_DRAIN_FRACTION, drain_budget, shutdown_budget};
#[cfg(any(feature = "task-sql", feature = "task-redis"))]
use super::budget::{STORE_CLOSE_FLOOR, STORE_CLOSE_FRACTION};
use super::encryption::check_encryption;
use crate::task::TaskService;
#[cfg(any(feature = "task-sql", feature = "task-redis"))]
use std::sync::Arc;

impl kxed_core::plugin::Plugin for TaskPlugin {
    fn build(
        &mut self,
        ctx: &mut kxed_core::plugin::PluginBuild,
    ) -> kxed_core::plugin::PluginResult {
        ctx.register_trace_contributor(std::sync::Arc::new(
            crate::business_trace::BusinessTraceContributor,
        ))?;
        self.check_settings()?;
        self.check_cluster_scope(&ctx.app_state())?;
        Ok(())
    }

    fn check_config(
        &self,
        probe: &kxed_core::plugin::ProcessLocalProbe,
    ) -> kxed_core::plugin::PluginResult {
        self.check_settings()?;
        crate::task::validate_registry()
            .map_err(|error| error.to_string())?
            .warn_retention(self.durable());
        check_encryption(|| probe.config::<kxed_core::crypto::AppConfig>())
    }

    fn process_local_surfaces(
        &self,
        _probe: &kxed_core::plugin::ProcessLocalProbe,
    ) -> kxed_core::plugin::PluginResult<Vec<kxed_core::ProcessLocalUse>> {
        Ok(self.process_local_uses())
    }

    /// 任务处理器须在全部插件进入 `shutdown` 前退出，避免业务连接池提前关闭；排空等待由内部预算控制。
    fn declare(&self, declaration: &mut kxed_core::plugin::PluginDeclaration) {
        declaration.completion_barrier(kxed_core::plugin::CleanupBarrier::Drain);
    }

    async fn start(
        &mut self,
        ctx: kxed_core::plugin::PluginRun,
    ) -> kxed_core::plugin::PluginResult {
        check_encryption(|| ctx.config::<kxed_core::crypto::AppConfig>())?;
        #[cfg(feature = "task-sql")]
        if let Some(config) = &mut self.sql {
            if let Some(tables) = &self.tables {
                config.tables = tables.clone();
            }
            config.actor_id = ctx
                .config::<kxed_core::audit::AuditConfig>()?
                .actor_id_kind();
            if kxed_core::command::CommandProcess::is_active(&ctx.app_state())
                && let Some(file) = config.missing_relative_file()
            {
                return Err(format!("Task storage file {} does not exist: tasks.storage.url is a SQLite path relative to the working directory, and a command does not create an empty database that cannot hold the service's Tasks; run it in the service's working directory or set an absolute path", file.display()).into());
            }
            let store = crate::task::storage::SqlTaskStore::connect(config)
                .await
                .map_err(|error| error.to_string())?;
            self.store = Some(Arc::new(store.clone()));
            self.owned_store = Some(store);
        }
        #[cfg(feature = "task-redis")]
        if let Some(config) = &mut self.redis {
            config.actor_id = ctx
                .config::<kxed_core::audit::AuditConfig>()?
                .actor_id_kind();
            let store = crate::task::storage::RedisTaskStore::connect(config.clone())
                .await
                .map_err(|error| error.to_string())?;
            self.store = Some(Arc::new(store.clone()));
            self.owned_redis = Some(store);
        }
        if let Some(store) = self.store.as_ref().filter(|_| !self.checked_on_connect()) {
            crate::task::service::check_storage_health(&self.settings, store)
                .await
                .map_err(|error| error.to_string())?;
        }
        self.open_maintenance(&ctx).await?;
        let maintenance = self.maintenance_source();
        let service = TaskService::from_host_config(crate::task::service::HostConfig {
            settings: self.settings.clone(),
            adapter: self.adapter.clone(),
            cron_placement: self.cron_placement.clone(),
            control: self.control.clone(),
            state: ctx.app_state(),
            store: self.store.clone(),
            activation: Some(ctx.activation()),
            maintenance,
        })
        .map_err(|error| error.to_string())?;
        self.service = Some(service.clone());
        service.attach_middleware(self.middleware.iter().cloned().collect());
        service
            .census_names(self.settings.storage_startup_timeout)
            .await;
        let scope = self.store_scope(&ctx.app_state());
        service.attach_store_scope(scope.clone());
        let provided = ctx
            .provide(scope)
            .and_then(|_| ctx.provide(service.clone()));
        if let Err(error) = provided {
            let cleanup = service.shutdown().await;
            return match cleanup {
                Ok(()) => Err(error),
                Err(cleanup) => Err(format!("{error}; Task cleanup failed: {cleanup}").into()),
            };
        }
        ctx.spawn(
            "scheduler-supervisor",
            service.supervise(ctx.stop_token(), self.supervisor_draining.clone()),
        )?;
        Ok(())
    }

    async fn begin_drain(
        &mut self,
        _ctx: kxed_core::plugin::PluginStop,
    ) -> kxed_core::plugin::PluginResult {
        self.supervisor_draining.cancel();
        if let Some(service) = &self.service {
            service.begin_shutdown_drain();
        }
        Ok(())
    }

    async fn drain(
        &mut self,
        ctx: kxed_core::plugin::PluginStop,
    ) -> kxed_core::plugin::PluginResult {
        if let Some(service) = &self.service {
            // 为租约归还往返与后续插件清理分别预留预算，且各自上限控制在当前剩余时长的一半以内。
            let residual = ctx
                .slice(RESIDUAL_DRAIN_FRACTION, RESIDUAL_DRAIN_FLOOR)
                .min(ctx.remaining() / 2);
            let reserve = service.shutdown_reserve(ctx.remaining());
            // 抵扣自 SIGTERM 摘流起已排空的时长，避免在 drain_delay 后重复计满额排空时间。
            let remaining_drain_cap = self
                .drain_timeout
                .saturating_sub(service.shutdown_drain_elapsed());
            let drain = match service
                .drain_for(drain_budget(
                    ctx.remaining(),
                    residual,
                    reserve,
                    remaining_drain_cap,
                ))
                .await
            {
                Ok(()) => Ok(()),
                Err(crate::task::TaskControlError::Timeout) => {
                    tracing::warn!(
                        target: "kxed::task",
                        "task drain window elapsed; remaining in-flight tasks were cancelled and leases released cleanly"
                    );
                    Ok(())
                }
                Err(error) => Err(error),
            };
            let shutdown = match service
                .shutdown_for(shutdown_budget(ctx.remaining(), residual, reserve))
                .await
            {
                Ok(()) => Ok(()),
                Err(crate::task::TaskControlError::Timeout) => {
                    tracing::warn!(
                        target: "kxed::task",
                        "task shutdown window elapsed after abort and lease cleanup; continuing shutdown"
                    );
                    Ok(())
                }
                Err(error) => Err(error),
            };
            return match (drain, shutdown) {
                (Ok(()), Ok(())) => Ok(()),
                (Err(error), Ok(())) => Err(format!("Task drain failed: {error}").into()),
                (Ok(()), Err(error)) => Err(format!("Task cleanup failed: {error}").into()),
                (Err(drain), Err(shutdown)) => {
                    Err(format!("Task drain failed: {drain}; cleanup failed: {shutdown}").into())
                }
            };
        }
        Ok(())
    }

    async fn shutdown(
        &mut self,
        ctx: kxed_core::plugin::PluginStop,
    ) -> kxed_core::plugin::PluginResult {
        let result = if let Some(service) = self.service.take() {
            match service.shutdown_for(ctx.remaining()).await {
                Ok(()) => Ok(()),
                Err(crate::task::TaskControlError::Timeout) => {
                    tracing::warn!(
                        target: "kxed::task",
                        "task shutdown window elapsed after abort and lease cleanup; continuing shutdown"
                    );
                    Ok(())
                }
                Err(error) => Err(error.to_string()),
            }
        } else {
            Ok(())
        };
        #[cfg(feature = "task-redis")]
        if let Some(store) = self.owned_redis.take() {
            self.store = None;
            let close = store
                .close_for(ctx.slice(STORE_CLOSE_FRACTION, STORE_CLOSE_FLOOR))
                .await
                .map_err(|error| error.to_string());
            return match (result, close) {
                (Ok(()), Ok(())) => Ok(()),
                (Err(error), Ok(())) | (Ok(()), Err(error)) => Err(error.into()),
                (Err(task), Err(storage)) => Err(format!("{task}; {storage}").into()),
            };
        }
        #[cfg(feature = "task-sql")]
        if let (Some(store), Some(config)) = (self.owned_store.take(), &self.sql) {
            self.store = None;
            // 对齐 SeaOrmPlugin：关池等待以 2s+floor 为上限并为后续插件保留尾余量，超时记 WARN 继续停机。
            const SHUTDOWN_CLOSE_CAP: std::time::Duration = std::time::Duration::from_secs(2);
            const SHUTDOWN_TAIL_RESERVE: std::time::Duration = std::time::Duration::from_secs(1);
            let remaining = ctx.remaining();
            let reserve = SHUTDOWN_TAIL_RESERVE.min(remaining / 4);
            let available = remaining.saturating_sub(reserve);
            let budget = ctx
                .slice(STORE_CLOSE_FRACTION, STORE_CLOSE_FLOOR)
                .max(config.connect_timeout + STORE_CLOSE_FLOOR)
                .min(SHUTDOWN_CLOSE_CAP + STORE_CLOSE_FLOOR)
                .min(available);
            let close = match tokio::time::timeout(budget, store.close()).await {
                Ok(inner) => inner.map_err(|error| error.to_string()),
                Err(_) => {
                    tracing::warn!(
                        target: "kxed::task",
                        reason = "timeout",
                        "task storage close timed out; continuing shutdown"
                    );
                    Ok(())
                }
            };
            return match (result, close) {
                (Ok(()), Ok(())) => Ok(()),
                (Err(error), Ok(())) | (Ok(()), Err(error)) => Err(error.into()),
                (Err(task), Err(storage)) => Err(format!("{task}; {storage}").into()),
            };
        }
        let closed = self.close_maintenance().await;
        result.and(closed).map_err(Into::into)
    }
}
