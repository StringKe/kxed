use super::AppCtx;
use crate::events::{broadcast_with_runtime, push_with_runtime};
use crate::runtime::Runtime;
use kxed_core::command::CommandProcess;
use kxed_core::PushError;
use kxed_event::Event;
use kxed_fabric::{Reject, Uid};
use kxed_presence::{TopicMembers, TopicMembersError};
use std::future::Future;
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

    /// # Errors
    /// 只有没有任何目标接纳时返回 `BroadcastError::Rejected`；部分目标被拒时返回 `Ok`，被拒部分计入指标并写 warn。运维命令的进程里总是 `Rejected(Closed)`。
    fn broadcast<E: Event>(
        &self,
        topic: &str,
        event: E,
    ) -> std::result::Result<(), kxed_presence::BroadcastError>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxPush for C {
    fn push<E: Event>(
        &self,
        uid: impl Into<Uid>,
        event: E,
    ) -> impl Future<Output = std::result::Result<bool, PushError>> + Send + 'static {
        push_with_runtime(delivering_runtime(self.as_ref()), uid.into(), &event)
    }

    fn broadcast<E: Event>(
        &self,
        topic: &str,
        event: E,
    ) -> std::result::Result<(), kxed_presence::BroadcastError> {
        broadcast_with_runtime(&delivering_runtime(self.as_ref())?, topic, &event)
    }
}

/// 在线查询读本进程的 Presence 表副本；集群视图最终一致，语义见 capabilities/presence/README.md「在线查询」。
/// runtime 不在运行状态时一律按无人在线返回。
pub trait AppCtxPresence {
    fn is_online(&self, uid: impl Into<Uid>) -> bool;
    fn is_online_local(&self, uid: impl Into<Uid>) -> bool;
    fn online_count(&self) -> usize;
    /// 只有本进程视图，按连接计数；集群级成员列表用 [`Self::topic_members`]。
    fn local_topic_member_count(&self, topic: &str) -> usize;
    /// 集群级 topic 成员 uid（去重、按字节序，至多 `limit` 个，`limit` 取 1..=1024）。本进程部分强一致，
    /// 远端是各 live 成员应答那一刻的视图；2 秒内没应答的成员计入 `unreachable`。runtime 不可用时返回空结果。
    fn topic_members(
        &self,
        topic: &str,
        limit: usize,
    ) -> impl Future<Output = Result<TopicMembers, TopicMembersError>> + Send;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxPresence for C {
    fn is_online(&self, uid: impl Into<Uid>) -> bool {
        operational_runtime(self.as_ref())
            .is_ok_and(|runtime| runtime.presence.is_online(&uid.into()))
    }

    fn is_online_local(&self, uid: impl Into<Uid>) -> bool {
        operational_runtime(self.as_ref())
            .is_ok_and(|runtime| runtime.presence.is_online_local(&uid.into()))
    }

    fn online_count(&self) -> usize {
        operational_runtime(self.as_ref()).map_or(0, |runtime| runtime.presence.online_count())
    }

    fn local_topic_member_count(&self, topic: &str) -> usize {
        operational_runtime(self.as_ref()).map_or(0, |runtime| {
            runtime.topics.snapshot(topic).connections().len()
        })
    }

    fn topic_members(
        &self,
        topic: &str,
        limit: usize,
    ) -> impl Future<Output = Result<TopicMembers, TopicMembersError>> + Send {
        let runtime = operational_runtime(self.as_ref()).ok();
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
}

/// `AppState` 在停机后仍然可达，所以投递必须按 runtime 的运行状态判定，
/// 而不是按 runtime 是否还活着。
pub(crate) fn operational_runtime(ctx: &AppCtx) -> std::result::Result<Arc<Runtime>, Reject> {
    let view = ctx
        .state::<crate::assembly::RuntimeViewState>()
        .ok_or(Reject::Closed)?;
    if view.runtime.is_operational() {
        Ok(view.runtime.clone())
    } else {
        Err(Reject::Closed)
    }
}

/// 命令进程没有连接也不在集群里：`push` 与 `broadcast` 在这里只会「没人收到」，按投递面已关闭拒绝，不报成成功。
fn delivering_runtime(ctx: &AppCtx) -> std::result::Result<Arc<Runtime>, Reject> {
    if in_command_process(ctx) {
        return Err(Reject::Closed);
    }
    operational_runtime(ctx)
}

/// 本进程是运维命令的进程：出站投递与 `#[dispatch]` 据此拒绝。
pub(crate) fn in_command_process(ctx: &AppCtx) -> bool {
    CommandProcess::active(&ctx.app_state())
}
