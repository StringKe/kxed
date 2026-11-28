//! 本机 WebSocket 上的事件命令：执行期间把 `EventCtx::append_html` 的帧写给浏览器，命令返回后先写完通道里剩下的帧，回执由调用方随后写出，帧因此总早于回执到达。

use super::frames::send_bytes;
use crate::livecell::CommandTasks;
use kxed_core::{AppErr, Ws};
use kxed_livecell::{DecodedMessage, EncodedResponse, LivecellRuntime, RuntimeError, Viewer};
use std::ops::ControlFlow;

/// `Break` 表示写帧时连接已关闭；命令本身照常在 task group 里跑完。
pub(super) async fn handle_with_frames(
    socket: &Ws,
    runtime: &LivecellRuntime,
    commands: &CommandTasks,
    message: DecodedMessage,
    viewer: &Viewer,
) -> Result<ControlFlow<(), Result<EncodedResponse, RuntimeError>>, AppErr> {
    let (sender, mut frames) = tokio::sync::mpsc::unbounded_channel();
    let command = crate::livecell::commands::handle_detached_with_frames(
        runtime,
        commands,
        message,
        viewer,
        Some(sender),
    );
    tokio::pin!(command);
    let result = loop {
        tokio::select! {
            biased;
            result = &mut command => break result,
            Some(frame) = frames.recv() => {
                if send_bytes(socket, runtime, frame.bytes).await?.is_break() {
                    return Ok(ControlFlow::Break(()));
                }
            }
        }
    };
    while let Ok(frame) = frames.try_recv() {
        if send_bytes(socket, runtime, frame.bytes).await?.is_break() {
            return Ok(ControlFlow::Break(()));
        }
    }
    Ok(ControlFlow::Continue(result))
}
