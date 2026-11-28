use super::AppCtx;
use crate::assembly::RuntimeViewState;
use crate::events::broadcast_except_with_runtime;
use crate::runtime::Runtime;
use kxed_core::command::CommandProcess;
use kxed_core::ConnectionId;
use kxed_runtime::event::Event;
use kxed_runtime::fabric::Reject;
use kxed_runtime::presence::BroadcastError;
use std::future::IntoFuture;
use std::sync::Arc;

/// `ctx.broadcast(..)` 的结果，`.await` 时才投递，不等客户端确认。
#[must_use = "a broadcast is only delivered when awaited"]
pub struct Broadcast<E> {
    runtime: std::result::Result<Arc<Runtime>, Reject>,
    topic: String,
    event: E,
    except: Option<ConnectionId>,
}

impl<E> Broadcast<E> {
    pub(crate) fn new(
        runtime: std::result::Result<Arc<Runtime>, Reject>,
        topic: &str,
        event: E,
    ) -> Self {
        Self {
            runtime,
            topic: topic.to_owned(),
            event,
            except: None,
        }
    }

    /// 跳过这条连接，常用于发送者已在本地更新界面的场景。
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

/// 在线查询在分发的命令里调用时记下一次，命令结束后写 note；必须在返回 future 之前同步调用。
pub(crate) fn presence_runtime(ctx: &AppCtx) -> std::result::Result<Arc<Runtime>, Reject> {
    crate::app::cli::note_presence_query();
    operational_runtime(ctx)
}

/// `AppState` 在停机后仍然可达，所以投递必须按 runtime 的运行状态判定，而不是按 runtime 是否还活着。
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
pub(crate) fn delivering_runtime(ctx: &AppCtx) -> std::result::Result<Arc<Runtime>, Reject> {
    let view = ctx.state::<RuntimeViewState>().ok_or(Reject::Closed)?;
    if view.command_process {
        return Err(Reject::Closed);
    }
    operational(&view)
}

/// 没有 runtime 视图的上下文（离线命令）才用它判断命令进程；有视图时读 [`RuntimeViewState::command_process`]。
pub(crate) fn offline_command_process(ctx: &AppCtx) -> bool {
    CommandProcess::is_active(&ctx.app_state())
}
