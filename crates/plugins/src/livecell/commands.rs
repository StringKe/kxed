//! 浏览器命令的执行面：会写 store 的命令在 plugin task group 里跑完，只读 QUERY 随调用方取消。

use crate::livecell::{
    as_viewer,
    assembly::{carry_settled, log_command_error},
};
use futures_util::FutureExt;
use kxed_core::plugin::{PluginTaskAborted, PluginTasks};
use kxed_livecell::{
    ClientKind, ClientMessage, DecodedMessage, EncodedResponse, LivecellRuntime, Locale, Remounted,
    RuntimeError, Viewer,
};
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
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

/// 调用方会在 handler await 中途被丢弃（HTTP 断开、转发超时后的 CancelAsk），此时 handler 已写的 store 尚未记入 revision 与 processed，同一 event_id 重放会再次执行副作用。
/// 命令因此登记进 task group：调用方 await 时就地执行，中途被丢弃时剩余部分转交 task group 跑完；drain 按剩余窗口减去 Livecell 预留 join 它们，排队上限由 engine 按 page 执行。
pub(crate) async fn handle_detached(
    runtime: &LivecellRuntime,
    commands: &CommandTasks,
    message: DecodedMessage,
    viewer: &Viewer,
) -> Result<EncodedResponse, RuntimeError> {
    handle_detached_with_frames(runtime, commands, message, viewer, None).await
}

/// `frames` 收 `EventCtx::append_html` 在事件中途送出的帧，见 `LivecellRuntime::handle_decoded_with_frames`。
pub(crate) async fn handle_detached_with_frames(
    runtime: &LivecellRuntime,
    commands: &CommandTasks,
    message: DecodedMessage,
    viewer: &Viewer,
    frames: Option<Frames>,
) -> Result<EncodedResponse, RuntimeError> {
    // 只读 QUERY 没有要保全的副作用：调用方断开时一起取消，不再占着慢 page 的锁队列。
    // 未装入 task group 只发生在 start 之前直接构造的转发器上，此时没有可登记的宿主。
    let response = match (message.kind, commands.tasks.get()) {
        (ClientKind::Query, _) | (_, None) => {
            as_viewer(runtime, viewer, handle(runtime, message, viewer, frames)).await
        }
        (_, Some(tasks)) => run_tracked(runtime, tasks, message, viewer, frames).await,
    };
    if let Ok(EncodedResponse { response, .. }) = &response {
        if let Some(error) = &response.error {
            log_command_error(&commands.warnings, error);
        }
    }
    response
}

/// 重挂会登记新 page 并摘除待替换的 page：调用方中途断开会截断组件的 `drop_component`，新 page 的 token 也到不了浏览器，因此与其他写命令一样在 task group 里跑完。
pub(crate) async fn remount_detached(
    runtime: &LivecellRuntime,
    commands: &CommandTasks,
    message: ClientMessage,
    viewer: &Viewer,
    session: Option<&str>,
    locale: Locale,
) -> Result<Remounted, RuntimeError> {
    let Some(tasks) = commands.tasks.get() else {
        let remounted = runtime.remount_localized(message, viewer, session, locale);
        return as_viewer(runtime, viewer, remounted).await;
    };
    let runtime = runtime.clone();
    let viewer = viewer.clone();
    let session = session.map(str::to_owned);
    let busy = runtime.clone();
    spawn_tracked(
        &busy,
        tasks,
        Box::pin(carry_settled(async move {
            let remounted = runtime.remount_localized(message, &viewer, session.as_deref(), locale);
            as_viewer(&runtime, &viewer, remounted).await
        })),
    )
    .await
}

type Frames = tokio::sync::mpsc::UnboundedSender<EncodedResponse>;

async fn handle(
    runtime: &LivecellRuntime,
    message: DecodedMessage,
    viewer: &Viewer,
    frames: Option<Frames>,
) -> Result<EncodedResponse, RuntimeError> {
    match frames {
        Some(frames) => {
            runtime
                .handle_decoded_with_frames(message, viewer, frames)
                .await
        }
        None => runtime.handle_decoded(message, viewer).await,
    }
}

async fn run_tracked(
    runtime: &LivecellRuntime,
    tasks: &PluginTasks,
    message: DecodedMessage,
    viewer: &Viewer,
    frames: Option<Frames>,
) -> Result<EncodedResponse, RuntimeError> {
    let busy = runtime;
    let runtime = runtime.clone();
    let viewer = viewer.clone();
    spawn_tracked(
        busy,
        tasks,
        Box::pin(carry_settled(async move {
            as_viewer(
                &runtime,
                &viewer,
                handle(&runtime, message, &viewer, frames),
            )
            .await
        })),
    )
    .await
}

/// 命令 future 的状态机有数 KB，按值传过 catch_unwind、span 与 detachable 每层都要整块拷贝；创建时装箱后各层只搬指针。
type CommandFuture<T> = Pin<Box<dyn Future<Output = Result<T, RuntimeError>> + Send>>;

/// 调用方在命令结束前离开时置位：此后的 panic 已无人接收，只能记日志。
/// 置位在 `Drop` 里先于字段析构，命令转交 task group 之前标记已经可见。
struct Departure<F> {
    left: Option<Arc<AtomicBool>>,
    command: F,
}

impl<F> Drop for Departure<F> {
    fn drop(&mut self) {
        if let Some(left) = self.left.take() {
            left.store(true, Ordering::Release);
        }
    }
}

pub(crate) async fn spawn_tracked<T: Send + 'static>(
    runtime: &LivecellRuntime,
    tasks: &PluginTasks,
    work: CommandFuture<T>,
) -> Result<T, RuntimeError> {
    // 命令 panic 只回给发起它的调用方：转交 task group 后的 panic 不算 plugin task 失败，不让 readiness 变红。
    let left = Arc::new(AtomicBool::new(false));
    let caller_left = left.clone();
    let work = async move {
        let outcome = AssertUnwindSafe(work).catch_unwind().await;
        if outcome.is_err() && caller_left.load(Ordering::Acquire) {
            tracing::error!(target: "kxed::livecell", "livecell command panicked after its caller left");
        }
        outcome
    }
    .in_current_span();
    // task group 满额或已停止接纳：命令没有开始执行，回可重试的 Busy。
    let Ok(command) = tasks.detachable("livecell-command", work) else {
        runtime.record_command_busy();
        return Err(RuntimeError::Busy {
            resource: "plugin task group",
        });
    };
    let mut departure = Departure {
        left: Some(left),
        command,
    };
    let outcome = (&mut departure.command).await;
    departure.left = None;
    match outcome {
        Ok(Ok(response)) => response,
        Ok(Err(panic)) => std::panic::resume_unwind(panic),
        Err(PluginTaskAborted) => Err(RuntimeError::Interrupted),
    }
}
