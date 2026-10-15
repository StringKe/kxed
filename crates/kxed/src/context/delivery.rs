use super::AppCtx;
use crate::assembly::RuntimeViewState;
use crate::events::{broadcast_except_with_runtime, push_with_runtime};
use crate::runtime::Runtime;
use kxed_core::command::CommandProcess;
use kxed_core::{CloseReason, ConnectionId, PushError};
use kxed_event::Event;
use kxed_fabric::{Reject, Uid};
use kxed_presence::{BroadcastError, TopicMembers, TopicMembersError, TopicPresence};
use std::future::{Future, IntoFuture};
use std::sync::Arc;

/// 推送依赖 facade 的连接 runtime，进不了 kernel 的 `AppCtx`：facade 用扩展 trait 补回
/// 面向 uid 与 topic 的类型化投递。
pub trait AppCtxPush {
    /// 推给该 uid 的全部在线连接，`Ok(false)` 表示此刻没有在线连接（不是错误）。已知 owner 时只入队不等确认，`Ok(true)` 不代表客户端已收到；route 为空的收敛期才向候选扇出并最多等 1 秒确认。
    /// # Errors
    /// `PushError::Unconfirmed` 是收敛期等确认超时或断连，帧可能已送达，不能自动重发；`Rejected` 表示确定没有送达（满载、超限、关闭），不包括离线。运维命令的进程里总是 `Rejected(Closed)`。
    fn push<E: Event>(
        &self,
        uid: impl Into<Uid>,
        event: E,
    ) -> impl Future<Output = std::result::Result<bool, PushError>> + Send + 'static;

    /// 投给加入 `topic` 的全部连接：`ctx.broadcast(topic, event).await?`；`.except(ws.connection_id())` 排除发送者自己的连接。
    /// # Errors
    /// 只有没有任何目标接纳时返回 `BroadcastError::Rejected`；部分目标被拒时返回 `Ok`，被拒部分计入指标并写 warn。运维命令的进程里总是 `Rejected(Closed)`。
    fn broadcast<E: Event>(&self, topic: &str, event: E) -> Broadcast<E>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxPush for C {
    fn push<E: Event>(
        &self,
        uid: impl Into<Uid>,
        event: E,
    ) -> impl Future<Output = std::result::Result<bool, PushError>> + Send + 'static {
        push_with_runtime(delivering_runtime(self.as_ref()), uid.into(), &event)
    }

    fn broadcast<E: Event>(&self, topic: &str, event: E) -> Broadcast<E> {
        Broadcast {
            runtime: delivering_runtime(self.as_ref()),
            topic: topic.to_owned(),
            event,
            except: None,
        }
    }
}

/// `ctx.broadcast(..)` 的结果，`.await` 时才投递，不等客户端确认。
#[must_use = "a broadcast is only delivered when awaited"]
pub struct Broadcast<E> {
    runtime: std::result::Result<Arc<Runtime>, Reject>,
    topic: String,
    event: E,
    except: Option<ConnectionId>,
}

impl<E> Broadcast<E> {
    /// 跳过这条连接，常用于发送者已在本地更新界面的场景（Laravel 的 `toOthers`）。
    /// 发送者的连接总在发起广播的进程上，排除只作用于本进程的扇出，其余进程照常投递。
    pub fn except(mut self, connection: impl Into<Option<ConnectionId>>) -> Self {
        self.except = connection.into();
        self
    }
}

impl<E: Event> IntoFuture for Broadcast<E> {
    type Output = std::result::Result<(), BroadcastError>;
    type IntoFuture = std::future::Ready<Self::Output>;

    fn into_future(self) -> Self::IntoFuture {
        std::future::ready(
            self.runtime
                .map_err(BroadcastError::from)
                .and_then(|runtime| {
                    broadcast_except_with_runtime(
                        &runtime,
                        &self.topic,
                        &self.event,
                        self.except.map(ConnectionId::get),
                    )
                }),
        )
    }
}

/// 在线查询读本进程的 Presence 表副本；集群视图最终一致，语义见 capabilities/presence/README.md「在线查询」。
/// runtime 不在运行状态时一律按无人在线返回。
pub trait AppCtxPresence {
    fn is_online(&self, uid: impl Into<Uid>) -> bool;
    fn is_online_local(&self, uid: impl Into<Uid>) -> bool;
    fn online_count(&self) -> usize;
    /// 只有本进程视图，按连接计数；集群级成员列表用 [`Self::topic_members`]。
    fn topic_member_count_local(&self, topic: &str) -> usize;
    /// 集群级 topic 成员 uid（去重、按字节序，至多 `limit` 个，`limit` 取 1..=1024）。本进程部分强一致，
    /// 远端是各 live 成员应答那一刻的视图；2 秒内没应答的成员计入 `unreachable`。runtime 不可用时返回空结果。
    fn topic_members(
        &self,
        topic: &str,
        limit: usize,
    ) -> impl Future<Output = Result<TopicMembers, TopicMembersError>> + Send;

    /// 被跟踪的成员及其元数据（`Ws::join_with` 或 presence channel 登记），读本进程持有的全集群副本，不发网络请求；`limit` 取 1..=1024。
    fn topic_presence(&self, topic: &str, limit: usize)
        -> Result<TopicPresence, TopicMembersError>;

    /// 关闭全集群绑定到 `uid` 的连接，客户端收到 `reason` 的 close code（4001 或 1008）后不再重连；返回本进程关闭的条数。
    /// # Errors
    /// 投递面已停止 `Closed`（运维命令进程同样如此）；有存活进程没收到通知 `Busy`，本进程的连接已关闭，重试是幂等的。
    fn disconnect_user(&self, uid: impl Into<Uid>, reason: CloseReason) -> Result<usize, Reject>;
}

/// 在线查询在分发的命令里调用时记下一次，命令结束后写 note；必须在返回 future 之前同步调用。
fn presence_runtime(ctx: &AppCtx) -> std::result::Result<Arc<Runtime>, Reject> {
    crate::app::cli::note_presence_query();
    operational_runtime(ctx)
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxPresence for C {
    fn is_online(&self, uid: impl Into<Uid>) -> bool {
        presence_runtime(self.as_ref()).is_ok_and(|runtime| runtime.presence.is_online(&uid.into()))
    }

    fn is_online_local(&self, uid: impl Into<Uid>) -> bool {
        presence_runtime(self.as_ref())
            .is_ok_and(|runtime| runtime.presence.is_online_local(&uid.into()))
    }

    fn online_count(&self) -> usize {
        presence_runtime(self.as_ref()).map_or(0, |runtime| runtime.presence.online_count())
    }

    fn topic_member_count_local(&self, topic: &str) -> usize {
        presence_runtime(self.as_ref()).map_or(0, |runtime| {
            runtime.topics.snapshot(topic).connections().len()
        })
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
            let deadline = kxed_presence::TOPIC_MEMBERS_DEADLINE;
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

    fn disconnect_user(&self, uid: impl Into<Uid>, reason: CloseReason) -> Result<usize, Reject> {
        delivering_runtime(self.as_ref())?
            .presence
            .disconnect_user(&uid.into(), reason)
    }
}

/// `AppState` 在停机后仍然可达，所以投递必须按 runtime 的运行状态判定，
/// 而不是按 runtime 是否还活着。
pub(crate) fn operational_runtime(ctx: &AppCtx) -> std::result::Result<Arc<Runtime>, Reject> {
    let view = ctx.state::<RuntimeViewState>().ok_or(Reject::Closed)?;
    operational(&view)
}

pub(crate) fn operational(view: &RuntimeViewState) -> std::result::Result<Arc<Runtime>, Reject> {
    if view.runtime.is_operational() {
        Ok(view.runtime.clone())
    } else {
        Err(Reject::Closed)
    }
}

/// 命令进程没有连接也不在集群里：`push` 与 `broadcast` 在这里只会「没人收到」，按投递面已关闭拒绝，不报成成功。
/// 是不是命令进程读视图里启动时记下的结论，与运行状态同一次取 state。
fn delivering_runtime(ctx: &AppCtx) -> std::result::Result<Arc<Runtime>, Reject> {
    let view = ctx.state::<RuntimeViewState>().ok_or(Reject::Closed)?;
    if view.command_process {
        return Err(Reject::Closed);
    }
    operational(&view)
}

/// 没有 runtime 视图的上下文（离线命令）才用它判断命令进程；有视图时读 [`RuntimeViewState::command_process`]。
pub(crate) fn offline_command_process(ctx: &AppCtx) -> bool {
    CommandProcess::active(&ctx.app_state())
}
