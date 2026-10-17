use crate::config::{check_single_connection, PresenceConfig};
use crate::types::SHUTDOWN_LIMIT;
use crate::PresenceRuntime;
use kxed_core::plugin::{Plugin, PluginResult, PluginRun, PluginStop};
use kxed_core::{ConnectionControl, ConnectionControlHandle, ProcessTopology};
use kxed_fabric::{FabricHandle, Uid};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone)]
pub struct PresenceService {
    runtime: Arc<PresenceRuntime>,
}

impl PresenceService {
    pub fn runtime(&self) -> &Arc<PresenceRuntime> {
        &self.runtime
    }

    pub fn is_online(&self, uid: &Uid) -> bool {
        self.runtime.is_online(uid)
    }

    pub fn is_online_local(&self, uid: &Uid) -> bool {
        self.runtime.is_online_local(uid)
    }

    pub fn online_count(&self) -> usize {
        self.runtime.online_count()
    }

    pub fn local_online_count(&self) -> usize {
        self.runtime.local_online_count()
    }

    pub fn topic_presence(
        &self,
        topic: &str,
        limit: usize,
    ) -> Result<crate::TopicPresence, crate::TopicMembersError> {
        self.runtime.topic_presence(topic, limit)
    }
}

#[derive(Default)]
pub struct PresencePlugin {
    service: Option<Arc<PresenceService>>,
    single_connection_configured: bool,
}

impl PresencePlugin {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Plugin for PresencePlugin {
    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<PresenceConfig>()?;
        let fabric = ctx.require_state::<FabricHandle>()?;
        let runtime =
            PresenceRuntime::managed(fabric.as_ref().clone()).map_err(|error| error.to_string())?;
        runtime.set_max_owner_routes(config.max_owner_routes);
        if config.single_connection {
            runtime.set_single_connection(true);
        }
        self.single_connection_configured = config.single_connection;
        let control: Arc<dyn ConnectionControl> = runtime.clone();
        let provided = ctx
            .provide(ConnectionControlHandle::new(control))
            .and_then(|_| {
                ctx.provide(PresenceService {
                    runtime: runtime.clone(),
                })
            });
        match provided {
            Ok(service) => {
                self.service = Some(service);
                ctx.spawn("reconcile", async move {
                    runtime.run().await;
                    Ok(())
                })
            }
            Err(error) => {
                runtime.abort();
                Err(error)
            }
        }
    }

    /// 业务 plugin 在自己的 `start` 里调用 `set_single_connection`，晚于本 plugin 的 `start`，
    /// 所以单登录的拓扑判定放在 `ready`。
    async fn ready(&mut self, ctx: PluginRun) -> PluginResult {
        if let Some(service) = &self.service {
            let topology = ctx.require_state::<ProcessTopology>()?;
            check_single_connection(
                &topology,
                self.single_connection_configured,
                service.runtime.is_single_connection(),
            );
        }
        Ok(())
    }

    async fn drain(&mut self, ctx: PluginStop) -> PluginResult {
        if let Some(service) = &self.service {
            service
                .runtime
                .drain_with_timeout(presence_budget(ctx.remaining()))
                .await
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    async fn shutdown(&mut self, ctx: PluginStop) -> PluginResult {
        let Some(service) = self.service.clone() else {
            return Ok(());
        };
        let result = service
            .runtime
            .shutdown_with_timeout(presence_budget(ctx.remaining()))
            .await
            .map_err(|error| error.to_string().into());
        self.service.take();
        result
    }
}

impl Drop for PresencePlugin {
    fn drop(&mut self) {
        if let Some(service) = self.service.take() {
            service.runtime.abort();
        }
    }
}

/// Presence 退出重试上限是本 crate 自己的 SHUTDOWN_LIMIT，不放大成 lifecycle 的全局预算。
fn presence_budget(remaining: Duration) -> Duration {
    remaining.min(SHUTDOWN_LIMIT)
}
