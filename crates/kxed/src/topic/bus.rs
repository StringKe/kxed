//! 契约事件的总线实现：发布经 facade 的 topic 扇出送给连接与进程内订阅者，并交给 Livecell 页面；
//! 订阅把 topic 成员上的事件变成一条流。core 只认 `TopicBus`，不认识这两种传输。

use crate::context::delivery::delivering_runtime;
use crate::events::broadcast_named;
use futures_util::future::BoxFuture;
use futures_util::StreamExt;
use kxed_core::{AppCtx, AppErr};
use kxed_runtime::procedure::{EventStream, SharedTopicBus, TopicBus, TopicEvent};

const PROCEDURE_TOPIC_PREFIX: &str = "\0procedure:";

fn scoped_topic(topic: &str) -> String {
    format!("{PROCEDURE_TOPIC_PREFIX}{topic}")
}

/// 宿主在装配时放进 `AppState`，`ctx.publish` 与带 `topic` 的订阅经它投递；命名空间与客户端 `Socket` 隔离。
pub(crate) struct InstalledTopicBus;

impl TopicBus for InstalledTopicBus {
    fn publish(
        &self,
        ctx: AppCtx,
        topic: String,
        event: TopicEvent,
    ) -> BoxFuture<'static, Result<usize, AppErr>> {
        Box::pin(async move {
            let runtime = delivering_runtime(&ctx)?;
            let scoped = scoped_topic(&topic);
            broadcast_named(
                &runtime,
                &scoped,
                &event.name,
                &event.payload,
                event.seq,
                event.epoch.as_deref(),
            )?;
            Ok(1)
        })
    }

    fn subscribe(
        &self,
        ctx: AppCtx,
        topic: String,
    ) -> BoxFuture<'static, Result<EventStream, AppErr>> {
        Box::pin(async move {
            let runtime = delivering_runtime(&ctx)?;
            let scoped = scoped_topic(&topic);
            let subscription = crate::topic::subscribe(&runtime, &scoped)?;
            Ok(subscription
                .map(|item| {
                    item.map(|message| TopicEvent {
                        seq: message.seq,
                        epoch: message.epoch,
                        name: message.name,
                        payload: message.payload,
                    })
                })
                .boxed())
        })
    }
}

/// 装配期注册：没有它时 `ctx.publish` 与带 `topic` 的订阅都是接线错误。
pub(crate) fn install(
    plugins: &mut crate::plugin::PluginManager,
) -> Result<(), crate::plugin::PluginError> {
    let bus: std::sync::Arc<dyn TopicBus> = std::sync::Arc::new(InstalledTopicBus);
    plugins.provide(SharedTopicBus::new(bus))?;
    Ok(())
}
