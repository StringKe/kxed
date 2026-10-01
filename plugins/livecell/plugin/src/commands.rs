//! 浏览器命令的执行面：会写 store 的命令在 plugin task group 里跑完，只读 QUERY 随调用方取消。

use crate::{as_viewer, assembly::log_command_error};
use futures_util::FutureExt;
use kxed_core::plugin::{PluginResult, PluginTasks};
use kxed_livecell::{
    ClientKind, ClientMessage, LivecellRuntime, Remounted, RuntimeError, ServerMessage, Viewer,
};
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, OnceLock};
use tracing::Instrument;

/// build 期挂上的 WS 路由与转发器都早于 task group 存在，start 期再装入同一份 PluginTasks。
/// 各克隆共用同一个告警窗口：组件错误的日志随命令速率增长，按窗口合并。
#[derive(Clone, Default)]
pub(crate) struct CommandTasks {
    tasks: Arc<OnceLock<PluginTasks>>,
    warnings: Arc<kxed_livecell::WarnWindow>,
}

impl CommandTasks {
    pub(crate) fn installed(tasks: PluginTasks) -> Self {
        let commands = Self::default();
        commands.install(tasks);
        commands
    }

    pub(crate) fn install(&self, tasks: PluginTasks) {
        let _ = self.tasks.set(tasks);
    }
}

/// 调用方会在 handler await 中途被丢弃（HTTP 断开、转发超时后的 CancelAsk）。handler 已写的 store
/// 这时还没记入 revision 与 processed，同一 event_id 重放会再执行一次副作用，所以命令在登记进
/// task group 的独立 task 里跑完；drain 按剩余窗口 join 它们，排队上限由 engine 按 page 执行。
pub(crate) async fn handle_detached(
    runtime: &LivecellRuntime,
    commands: &CommandTasks,
    message: ClientMessage,
    viewer: &Viewer,
) -> Result<ServerMessage, RuntimeError> {
    // 只读 QUERY 没有要保全的副作用：调用方断开时一起取消，不再占着慢 page 的锁队列。
    // 未装入 task group 只发生在 start 之前直接构造的转发器上，此时没有可登记的宿主。
    let response = match (message.kind, commands.tasks.get()) {
        (ClientKind::Query, _) | (_, None) => {
            as_viewer(viewer, runtime.handle(message, viewer)).await
        }
        (_, Some(tasks)) => run_tracked(runtime, tasks, message, viewer).await,
    };
    if let Ok(ServerMessage {
        error: Some(error), ..
    }) = &response
    {
        log_command_error(&commands.warnings, error);
    }
    response
}

/// 重挂同样会登记新 page 并摘除旧 page：调用方中途断开会截断旧组件的 `drop_component`，
/// 新 page 的 token 也到不了浏览器，所以与其他写命令一样在 task group 里跑完。
pub(crate) async fn remount_detached(
    runtime: &LivecellRuntime,
    commands: &CommandTasks,
    message: ClientMessage,
    viewer: &Viewer,
    session: Option<&str>,
) -> Result<Remounted, RuntimeError> {
    let Some(tasks) = commands.tasks.get() else {
        return as_viewer(viewer, runtime.remount(message, viewer, session)).await;
    };
    let runtime = runtime.clone();
    let viewer = viewer.clone();
    let session = session.map(str::to_owned);
    let busy = runtime.clone();
    spawn_tracked(&busy, tasks, async move {
        let remounted = runtime.remount(message, &viewer, session.as_deref());
        as_viewer(&viewer, remounted).await
    })
    .await
}

async fn run_tracked(
    runtime: &LivecellRuntime,
    tasks: &PluginTasks,
    message: ClientMessage,
    viewer: &Viewer,
) -> Result<ServerMessage, RuntimeError> {
    let busy = runtime;
    let runtime = runtime.clone();
    let viewer = viewer.clone();
    spawn_tracked(busy, tasks, async move {
        as_viewer(&viewer, runtime.handle(message, &viewer)).await
    })
    .await
}

async fn spawn_tracked<T: Send + 'static>(
    runtime: &LivecellRuntime,
    tasks: &PluginTasks,
    work: impl Future<Output = Result<T, RuntimeError>> + Send + 'static,
) -> Result<T, RuntimeError> {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let command = async move {
        let outcome = AssertUnwindSafe(work).catch_unwind().await;
        let _ = sender.send(outcome);
        let finished: PluginResult = Ok(());
        finished
    };
    // task group 满额或已停止接纳：命令没有开始执行，回可重试的 Busy。
    if tasks
        .spawn("livecell-command", command.in_current_span())
        .is_err()
    {
        runtime.record_command_busy();
        return Err(RuntimeError::Busy {
            resource: "plugin task group",
        });
    }
    match receiver.await {
        Ok(Ok(response)) => response,
        Ok(Err(panic)) => std::panic::resume_unwind(panic),
        Err(_) => Err(RuntimeError::Interrupted),
    }
}
