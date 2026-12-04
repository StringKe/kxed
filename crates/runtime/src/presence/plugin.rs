use crate::fabric::{FabricHandle, Uid};
use crate::presence::config::{check_single_connection, PresenceConfig};
use crate::presence::types::SHUTDOWN_LIMIT;
use crate::presence::PresenceRuntime;
use kxed_core::plugin::{Plugin, PluginResult, PluginRun, PluginStop};
use kxed_core::{ConnectionControl, ProcessTopology, SharedConnectionControl};
use std::sync::Arc;
use std::time::Duration;

/// 在线状态查询与成员跟踪服务句柄，封装本进程 [`PresenceRuntime`] 的只读查询接口。
#[derive(Clone)]
pub struct PresenceService {
    runtime: Arc<PresenceRuntime>,
}

impl PresenceService {
    /// 获取底层 [`PresenceRuntime`] 引用。
    pub fn runtime(&self) -> &Arc<PresenceRuntime> {
        &self.runtime
    }

    /// 判断指定 `uid` 在集群任一节点上是否在线。
    pub fn is_online(&self, uid: &Uid) -> bool {
        self.runtime.is_online(uid)
    }

    /// 判断指定 `uid` 在当前进程上是否持有活跃连接。
    pub fn is_online_local(&self, uid: &Uid) -> bool {
        self.runtime.is_online_local(uid)
    }

    /// 返回集群内当前在线的去重 `uid` 总数。
    pub fn online_count(&self) -> usize {
        self.runtime.online_count()
    }

    /// 返回当前进程持有的在线去重 `uid` 数量。
    pub fn online_count_local(&self) -> usize {
        self.runtime.online_count_local()
    }

    /// 按 `uid` 字节序读取指定 `topic` 中已跟踪的最多 `limit` 名成员及其元数据。
    pub fn topic_presence(
        &self,
        topic: &str,
        limit: usize,
    ) -> Result<crate::presence::TopicPresence, crate::presence::TopicMembersError> {
        self.runtime.topic_presence(topic, limit)
    }

    /// 零跨进程请求判断本机同步副本中指定 `topic` 是否有已登记成员。
    pub fn has_topic_presence(
        &self,
        topic: &str,
    ) -> Result<bool, crate::presence::TopicMembersError> {
        self.runtime.has_topic_presence(topic)
    }

    /// 零跨进程请求返回本机同步副本中指定 `topic` 的去重在线成员数。
    pub fn topic_presence_count(
        &self,
        topic: &str,
    ) -> Result<usize, crate::presence::TopicMembersError> {
        self.runtime.topic_presence_count(topic)
    }
}

/// 在线状态能力插件：启动反熵协调循环、提供 [`PresenceService`] 与连接控制接口，并在停机时广播最终空快照。
#[derive(Default)]
pub struct PresencePlugin {
    service: Option<Arc<PresenceService>>,
    single_connection_configured: bool,
}

impl PresencePlugin {
    /// 创建默认在线状态插件实例。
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
            .provide(SharedConnectionControl::new(control))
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

    /// 在全部插件完成 `start` 后核对单点登录配置在集群拓扑中的一致性。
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
                .drain_for(presence_budget(ctx.remaining()))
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
            .shutdown_for(presence_budget(ctx.remaining()))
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
