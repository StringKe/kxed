//! facade 的扩展 trait：推送、在线查询与事件发布依赖 facade 的连接 runtime 与 Task 存储，进不了 kernel 的 `AppCtx`。

use crate::assembly::Emit;
use crate::context::{delivering_runtime, presence_runtime, Broadcast};
use crate::events::push_with_runtime;
use crate::topic::TopicSubscription;
use crate::AppCtx;
use kxed_core::{CloseReason, PushError};
use kxed_runtime::event::Event;
use kxed_runtime::fabric::{Reject, Uid};
use kxed_runtime::presence::{TopicMembers, TopicMembersError, TopicPresence};
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};

/// 面向 uid 与 topic 的类型化投递。
pub trait AppCtxPush {
    /// 推给该 uid 的全部在线连接，`Ok(false)` 表示此刻没有在线连接（不是错误）。已知 owner 时只入队不等确认，`Ok(true)` 不代表客户端已收到；route 为空的收敛期才向候选扇出并最多等 1 秒确认。
    /// `PushError::Unconfirmed` 是收敛期等确认超时或断连，帧可能已送达，不能自动重发；`Rejected` 表示确定没有送达（满载、超限、关闭），不包括离线；`InvalidGuard` 是 `Uid::of` 的 guard 名不合规则。运维命令的进程里总是 `Rejected(Closed)`。
    fn push<E: Event>(
        &self,
        uid: impl Into<Uid>,
        event: E,
    ) -> impl Future<Output = std::result::Result<bool, PushError>> + Send + 'static;

    /// 投给加入 `topic` 的全部连接：`ctx.broadcast(topic, event).await?`；`.except(ws.connection_id())` 排除发送者自己的连接。
    /// 只有没有任何目标接纳时返回 `BroadcastError::Rejected`；部分目标被拒时返回 `Ok`，被拒部分计入指标并写 warn。运维命令的进程里总是 `Rejected(Closed)`。
    fn broadcast<E: Event>(&self, topic: &str, event: E) -> Broadcast<E>;

    /// 服务端代码订阅 `topic` 的广播，不经频道规则，本进程与其他进程的 `broadcast` 都以 [`TopicMessage`](crate::presence::TopicMessage) 送达；缓冲 64 条，满时丢新消息并计 `kxed_topic_subscription_drop_total`，丢弃返回值即退订。
    /// runtime 不在运行（含运维命令进程）是 `Closed`，topic 超过 65535 字节是 `TooLarge`，本进程 topic 成员数达到上限是 `Busy`。
    fn subscribe_topic(&self, topic: &str) -> Result<TopicSubscription, Reject>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxPush for C {
    fn push<E: Event>(
        &self,
        uid: impl Into<Uid>,
        event: E,
    ) -> impl Future<Output = std::result::Result<bool, PushError>> + Send + 'static {
        let uid = uid.into();
        let invalid = uid.has_invalid_guard();
        let pushing = push_with_runtime(delivering_runtime(self.as_ref()), uid, &event);
        async move {
            if invalid {
                return Err(PushError::InvalidGuard);
            }
            pushing.await
        }
    }

    fn broadcast<E: Event>(&self, topic: &str, event: E) -> Broadcast<E> {
        Broadcast::new(delivering_runtime(self.as_ref()), topic, event)
    }

    fn subscribe_topic(&self, topic: &str) -> Result<TopicSubscription, Reject> {
        if topic.len() > u16::MAX as usize {
            return Err(Reject::TooLarge);
        }
        crate::topic::subscribe(&delivering_runtime(self.as_ref())?, topic)
    }
}

/// 在线查询读本进程的 Presence 表副本；集群视图最终一致，语义见 `crates/runtime/docs/PRESENCE.md`「在线查询」。
/// runtime 不在运行状态时一律按无人在线返回；uid 的 guard 段不合规则（[`Uid::has_invalid_guard`]）时同样返回 false，并写一条 warn。
pub trait AppCtxPresence {
    fn is_online(&self, uid: impl Into<Uid>) -> bool;
    fn is_online_local(&self, uid: impl Into<Uid>) -> bool;
    fn online_count(&self) -> usize;
    /// 本进程持有未关闭连接的 uid 数，与 `/stat` 的 `presence.online_local` 同一个值。每次调用逐个分片加锁遍历本进程全部连接，与 bind、unbind 和推送争同一组分片锁；每个请求都要显示的人数用 [`Self::online_count`]（只读各 live 成员的计数）或自行缓存。
    fn online_count_local(&self) -> usize;
    /// 本进程加入 `topic` 的连接数，同一 uid 的两条连接计 2；集群级去重的成员 uid 用 [`Self::topic_members`]。
    fn topic_connection_count_local(&self, topic: &str) -> usize;
    /// 判断本进程是否有至少 1 条连接或 `TopicSubscription` 订阅了 `topic`（O(1)，不发网络请求）。
    fn has_topic_subscribers_local(&self, topic: &str) -> bool;
    /// 集群级 topic 成员 uid（去重、按字节序，至多 `limit` 个，`limit` 取 1..=1024）。本进程部分强一致，远端是各 live 成员应答那一刻的视图；2 秒内没应答的成员计入 `unreachable`。runtime 不可用时返回空结果。
    fn topic_members(
        &self,
        topic: &str,
        limit: usize,
    ) -> impl Future<Output = Result<TopicMembers, TopicMembersError>> + Send;

    /// 被跟踪的成员及其元数据（`Ws::join_with` 或 presence channel 登记），读本进程持有的全集群副本，不发网络请求；`limit` 取 1..=1024。
    fn topic_presence(&self, topic: &str, limit: usize)
        -> Result<TopicPresence, TopicMembersError>;

    /// 零跨进程请求判断本机同步的全集群 `topic_presence` 副本中 `topic` 是否有已登记成员，适合「有人看才查库发广播」短路优化。
    fn has_topic_presence(&self, topic: &str) -> Result<bool, TopicMembersError>;

    /// 零跨进程请求返回本机同步的全集群 `topic_presence` 副本中 `topic` 的去重在线成员数，避免克隆成员列表。
    fn topic_presence_count(&self, topic: &str) -> Result<usize, TopicMembersError>;

    /// 关闭全集群绑定到 `uid` 的连接，客户端收到 `reason` 对应的终局 close code（4001、4002 或 1008）后停止重连；返回本进程关闭的条数。
    /// 投递面已停止 `Rejected(Closed)`（运维命令进程同样如此）；有存活进程没收到通知 `Rejected(Busy)`，本进程的连接已关闭，重试是幂等的；guard 段不合规则是 `InvalidGuard`，没有关闭任何连接。
    fn disconnect_user(&self, uid: impl Into<Uid>, reason: CloseReason)
        -> Result<usize, PushError>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxPresence for C {
    fn is_online(&self, uid: impl Into<Uid>) -> bool {
        let uid = guarded(uid.into());
        presence_runtime(self.as_ref())
            .is_ok_and(|runtime| uid.is_some_and(|uid| runtime.presence.is_online(&uid)))
    }

    fn is_online_local(&self, uid: impl Into<Uid>) -> bool {
        let uid = guarded(uid.into());
        presence_runtime(self.as_ref())
            .is_ok_and(|runtime| uid.is_some_and(|uid| runtime.presence.is_online_local(&uid)))
    }

    fn online_count(&self) -> usize {
        presence_runtime(self.as_ref()).map_or(0, |runtime| runtime.presence.online_count())
    }

    fn online_count_local(&self) -> usize {
        presence_runtime(self.as_ref()).map_or(0, |runtime| runtime.presence.online_count_local())
    }

    fn topic_connection_count_local(&self, topic: &str) -> usize {
        presence_runtime(self.as_ref()).map_or(0, |runtime| {
            runtime.topics.snapshot(topic).connections().len()
        })
    }

    fn has_topic_subscribers_local(&self, topic: &str) -> bool {
        self.topic_connection_count_local(topic) > 0
    }

    fn topic_members(
        &self,
        topic: &str,
        limit: usize,
    ) -> impl Future<Output = Result<TopicMembers, TopicMembersError>> + Send {
        let runtime = presence_runtime(self.as_ref()).ok();
        async move {
            let Some(runtime) = runtime else {
                return Ok(TopicMembers::default());
            };
            let deadline = kxed_runtime::presence::TOPIC_MEMBERS_DEADLINE;
            runtime
                .presence
                .topic_members(topic, &*runtime, limit, deadline)
                .await
        }
    }

    fn topic_presence(
        &self,
        topic: &str,
        limit: usize,
    ) -> Result<TopicPresence, TopicMembersError> {
        presence_runtime(self.as_ref()).map_or(Ok(TopicPresence::default()), |runtime| {
            runtime.presence.topic_presence(topic, limit)
        })
    }

    fn has_topic_presence(&self, topic: &str) -> Result<bool, TopicMembersError> {
        presence_runtime(self.as_ref()).map_or(Ok(false), |runtime| {
            runtime.presence.has_topic_presence(topic)
        })
    }

    fn topic_presence_count(&self, topic: &str) -> Result<usize, TopicMembersError> {
        presence_runtime(self.as_ref()).map_or(Ok(0), |runtime| {
            runtime.presence.topic_presence_count(topic)
        })
    }

    fn disconnect_user(
        &self,
        uid: impl Into<Uid>,
        reason: CloseReason,
    ) -> Result<usize, PushError> {
        let uid = uid.into();
        if uid.has_invalid_guard() {
            return Err(PushError::InvalidGuard);
        }
        Ok(delivering_runtime(self.as_ref())?
            .presence
            .disconnect_user(&uid, reason)?)
    }
}

/// 在线查询返回 bool，写错 guard 名没有错误可带，只能按离线返回；每个进程写一条 warn，免得它看起来只是用户不在线。
fn guarded(uid: Uid) -> Option<Uid> {
    static WARNED: AtomicBool = AtomicBool::new(false);
    if !uid.has_invalid_guard() {
        return Some(uid);
    }
    if !WARNED.swap(true, Ordering::Relaxed) {
        tracing::warn!("is_online received a uid whose guard name is invalid, so it reports offline; check the guard passed to Uid::of");
    }
    None
}

/// 一次发布投递全部订阅者，发布写法与订阅者的种类无关：每个 `#[on(E, durable)]` 订阅者各接纳一条持久 Task，进程崩溃、重启或换进程执行都不丢；缺省与 `every_process` 订阅者不带 `.within` 时至多一次，带 `.within` 时在提交后至少一次（EVENT 第 1 节）。
/// 不带 `.within` 且没有 durable 订阅者时不要求 Task 存储。
pub trait AppCtxEvent {
    /// `ctx.emit(event).await?` 立即发布；`.key(..)` 与 `.within(..)` 见 [`Emit`]。
    fn emit<E: Event>(&self, event: E) -> Emit<'_, E>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxEvent for C {
    fn emit<E: Event>(&self, event: E) -> Emit<'_, E> {
        Emit::new(self.as_ref(), event)
    }
}
