//! 类型化推送：subscription 声明事件类型与 topic 模板，`ctx.publish::<E>(key, event)` 按事件类型反查，发布方与订阅方不共享字符串。投递由宿主经 [`TopicBus`] 完成，core 不认识任何传输。

use super::descriptor::EventRegistration;
use super::registry::procedures;
use futures_util::future::BoxFuture;
use futures_util::stream::BoxStream;
use kxed_core::{AppCtx, AppErr};
use serde::Serialize;
use serde_json::Value;
use std::sync::Arc;
use utoipa::ToSchema;

/// 声明了这个事件类型的 subscription；同一事件只能有一个，启动期核对。
pub fn event_owner(name: &str) -> Result<&'static EventRegistration, AppErr> {
    procedures()
        .filter_map(|registration| registration.descriptor.event.as_ref())
        .find(|declaration| (declaration.name)() == name)
        .ok_or_else(|| {
            AppErr::wiring(format!(
                "no subscription emits `{name}`; declare it with #[subscription(topic = \"..\")]"
            ))
        })
}

/// 订阅侧：input 的同名顶层标量字段填进模板的占位。
pub fn topic_of(declaration: &EventRegistration, input: &Value) -> Result<String, AppErr> {
    let (prefix, field, suffix) = split(declaration.topic).ok_or_else(|| {
        AppErr::wiring(format!(
            "topic template `{}` needs exactly one {{field}} placeholder",
            declaration.topic
        ))
    })?;
    let value = input.get(field).and_then(scalar).ok_or_else(|| {
        AppErr::bad_request(format!(
            "topic `{}` needs input field `{field}`",
            declaration.topic
        ))
    })?;
    Ok(format!("{prefix}{value}{suffix}"))
}

/// 发布侧：调用方给的是占位本身的值，模板的字段名只在订阅侧有意义。
pub fn topic_for(declaration: &EventRegistration, key: &str) -> Result<String, AppErr> {
    let (prefix, _, suffix) = split(declaration.topic).ok_or_else(|| {
        AppErr::wiring(format!(
            "topic template `{}` needs exactly one {{field}} placeholder",
            declaration.topic
        ))
    })?;
    let key = key.trim();
    if key.is_empty() || key.contains('/') {
        return Err(AppErr::bad_request(
            "publish key must be non-empty and must not contain `/`",
        ));
    }
    Ok(format!("{prefix}{key}{suffix}"))
}

/// 模板拆成前缀、字段名与后缀；占位不是恰好一个时 `None`。
pub fn split(template: &str) -> Option<(&str, &str, &str)> {
    let open = template.find('{')?;
    let close = template[open..].find('}')? + open;
    let rest = &template[close + 1..];
    if rest.contains('{') || rest.contains('}') {
        return None;
    }
    let field = &template[open + 1..close];
    if field.is_empty() {
        return None;
    }
    Some((&template[..open], field, rest))
}

fn scalar(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}

/// 补发读不到的序号时流以这个错误码结束，客户端重取快照或整体重拉。
pub const TOPIC_LAGGED: &str = "topic_lagged";
/// 一次续订至多补发的条数，超过时同样按 `topic_lagged` 让客户端重取快照。
pub const REPLAY_LIMIT: usize = 1024;

/// topic 上的一条事件：`name` 是契约里的事件名，`payload` 是它的 JSON；`seq` 是可靠订阅的序号，普通投递为 0；`epoch` 是可靠订阅的主题代际标识。
#[derive(Clone, Debug, PartialEq)]
pub struct TopicEvent {
    pub seq: u64,
    pub epoch: Option<String>,
    pub name: String,
    pub payload: Value,
}

/// 宿主的事件总线：发布把一条事件交给订阅了该 topic 的连接与页面，订阅给出该 topic 上的事件流。
pub trait TopicBus: Send + Sync {
    fn publish(
        &self,
        ctx: AppCtx,
        topic: String,
        event: TopicEvent,
    ) -> BoxFuture<'static, Result<usize, AppErr>>;

    /// 读到流结束时退订；`ctx` 决定本条订阅的身份与撤销。
    fn subscribe(
        &self,
        ctx: AppCtx,
        topic: String,
    ) -> BoxFuture<'static, Result<EventStream, AppErr>>;
}

pub type EventStream = BoxStream<'static, Result<TopicEvent, AppErr>>;

/// 可靠推送的序号与保留日志，由官方插件提供；`delivery = reliable` 的订阅与发布方经它补发。
pub trait ReliablePush: Send + Sync {
    /// 是否为进程内存储（例如内存实现）；多进程拓扑下由 `reliable_push` 本地数据面守卫拦截。
    fn is_process_local(&self) -> bool {
        false
    }

    /// 分配 topic 的下一个序号，并把这条事件写进保留日志。
    fn append(
        &self,
        ctx: AppCtx,
        topic: String,
        name: String,
        payload: Value,
    ) -> BoxFuture<'static, Result<u64, AppErr>>;

    /// 分配 topic 的下一个序号并返回当前主题代际 `epoch`；默认委托 [`Self::append`] 并返回 `(seq, None)`。
    fn append_with_epoch(
        &self,
        ctx: AppCtx,
        topic: String,
        name: String,
        payload: Value,
    ) -> BoxFuture<'static, Result<(u64, Option<String>), AppErr>> {
        let future = self.append(ctx, topic, name, payload);
        Box::pin(async move { Ok((future.await?, None)) })
    }

    /// 补发 `after` 之后的至多 `limit` 条；`lagged` 表示保留期已经丢掉更早的序号。
    fn replay(
        &self,
        ctx: AppCtx,
        topic: String,
        after: u64,
        limit: usize,
    ) -> BoxFuture<'static, Result<Replay, AppErr>>;

    /// 带主题代际校验的补发：若调用方提供 `epoch` 且与当前主题代际不一致，无论 `after` 大小如何均返回 `lagged = true`；
    /// 默认委托 [`Self::replay`]。
    fn replay_with_epoch(
        &self,
        ctx: AppCtx,
        topic: String,
        after: u64,
        epoch: Option<String>,
        limit: usize,
    ) -> BoxFuture<'static, Result<Replay, AppErr>> {
        let _ = epoch;
        self.replay(ctx, topic, after, limit)
    }
}

/// 一次补发的结果。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Replay {
    pub events: Vec<TopicEvent>,
    pub lagged: bool,
    pub epoch: Option<String>,
}

/// 宿主在 `build` 阶段放进 `AppState`；没有它时 `delivery = reliable` 的订阅启动失败。
#[derive(Clone)]
pub struct SharedReliablePush(Arc<dyn ReliablePush>);

impl SharedReliablePush {
    pub fn new(inner: Arc<dyn ReliablePush>) -> Self {
        Self(inner)
    }

    pub fn inner(&self) -> &dyn ReliablePush {
        self.0.as_ref()
    }
}

impl std::fmt::Debug for SharedReliablePush {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("SharedReliablePush")
    }
}

/// 宿主在 `build` 阶段放进 `AppState`；没有它时 `ctx.publish` 是接线错误。
#[derive(Clone)]
pub struct SharedTopicBus(Arc<dyn TopicBus>);

impl SharedTopicBus {
    pub fn new(inner: Arc<dyn TopicBus>) -> Self {
        Self(inner)
    }

    pub fn inner(&self) -> &dyn TopicBus {
        self.0.as_ref()
    }
}

impl std::fmt::Debug for SharedTopicBus {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("SharedTopicBus")
    }
}

/// 事件的发布入口，实现给 `AppCtx` 与持有它的类型。
pub trait AppCtxPublish {
    /// 按事件类型找到声明它的 subscription，把 `key` 填进 topic 模板后交给宿主投递；返回投递的目标数。
    /// # Errors
    /// 没有 subscription 声明该事件、没有登记 `TopicBus` 是 500，key 不合规或 input 缺字段是 400，宿主自身的失败原样返回。
    fn publish<E>(&self, key: &str, event: E) -> BoxFuture<'static, Result<usize, AppErr>>
    where
        E: Serialize + ToSchema + Send + 'static;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxPublish for C {
    fn publish<E>(&self, key: &str, event: E) -> BoxFuture<'static, Result<usize, AppErr>>
    where
        E: Serialize + ToSchema + Send + 'static,
    {
        let ctx = self.as_ref().clone();
        let key = key.to_owned();
        Box::pin(async move {
            let declaration = event_owner(&E::name())?;
            let topic = topic_for(declaration, &key)?;
            let name = (declaration.name)().into_owned();
            let payload = serde_json::to_value(&event).map_err(AppErr::internal)?;
            let Some(bus) = ctx.state::<SharedTopicBus>() else {
                return Err(AppErr::wiring(
                    "ctx.publish needs a TopicBus; the host registers one in build",
                ));
            };
            let (seq, epoch) = if declaration.delivery == super::Delivery::Reliable {
                let Some(reliable) = ctx.state::<SharedReliablePush>() else {
                    return Err(AppErr::wiring(
                        "delivery = reliable needs the `reliable-push` feature and ReliablePushPlugin",
                    ));
                };
                reliable
                    .inner()
                    .append_with_epoch(ctx.clone(), topic.clone(), name.clone(), payload.clone())
                    .await?
            } else {
                (0, None)
            };
            bus.inner()
                .publish(
                    ctx.clone(),
                    topic,
                    TopicEvent {
                        seq,
                        epoch,
                        name,
                        payload,
                    },
                )
                .await
        })
    }
}

#[cfg(test)]
mod tests;
