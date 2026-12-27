//! 本机 WebSocket 上的事件命令：执行期间把 `EventCtx::append_html` 的帧经有界缓冲写给浏览器，
//! 命令返回后先写完通道里剩下的帧，回执由调用方随后写出，帧因此总早于回执到达。
//! 慢客户端导致有界帧缓冲满载时立即关闭帧通道与连接，防止内存无界堆积。

use super::frames::send_bytes;
use crate::livecell::CommandTasks;
use kxed_core::{AppErr, Ws};
use kxed_livecell::{DecodedMessage, EncodedResponse, LivecellRuntime, RuntimeError, Viewer};
use std::future::Future;
use std::ops::ControlFlow;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::{Notify, mpsc};
use tokio::task::JoinHandle;

/// 单次事件命令在途流式 `append_html` 帧的默认有界缓冲容量。
pub(super) const DEFAULT_FRAME_BUFFER: usize = 64;

struct AbortOnDrop(JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// `Break` 表示写帧时连接已关闭或慢客户端触发背压断开；命令本身照常在 task group 里跑完。
pub(super) async fn handle_with_frames(
    socket: &Ws,
    runtime: &LivecellRuntime,
    commands: &CommandTasks,
    message: DecodedMessage,
    viewer: &Viewer,
) -> Result<ControlFlow<(), Result<EncodedResponse, RuntimeError>>, AppErr> {
    handle_with_frames_bounded(
        socket,
        runtime,
        commands,
        message,
        viewer,
        DEFAULT_FRAME_BUFFER,
    )
    .await
}

type InFlightSend<'a> = Pin<Box<dyn Future<Output = Result<ControlFlow<()>, AppErr>> + Send + 'a>>;

pub(super) async fn handle_with_frames_bounded(
    socket: &Ws,
    runtime: &LivecellRuntime,
    commands: &CommandTasks,
    message: DecodedMessage,
    viewer: &Viewer,
    buffer_capacity: usize,
) -> Result<ControlFlow<(), Result<EncodedResponse, RuntimeError>>, AppErr> {
    let capacity = buffer_capacity.max(1);
    let (bounded_tx, mut bounded_rx) = mpsc::channel::<EncodedResponse>(capacity);
    let (ingress_tx, mut ingress_rx) = mpsc::unbounded_channel::<EncodedResponse>();
    let overflowed = Arc::new(AtomicBool::new(false));
    let overflow_notify = Arc::new(Notify::new());
    let overflow_flag = Arc::clone(&overflowed);
    let overflow_wake = Arc::clone(&overflow_notify);
    let _bridge = AbortOnDrop(tokio::spawn(async move {
        while let Some(frame) = ingress_rx.recv().await {
            match bounded_tx.try_send(frame) {
                Ok(()) => {}
                Err(mpsc::error::TrySendError::Full(_)) => {
                    overflow_flag.store(true, Ordering::Release);
                    overflow_wake.notify_one();
                    break;
                }
                Err(mpsc::error::TrySendError::Closed(_)) => break,
            }
        }
    }));

    let command = crate::livecell::commands::handle_detached_with_frames(
        runtime,
        commands,
        message,
        viewer,
        Some(ingress_tx),
    );
    tokio::pin!(command);
    let overflow = overflow_notify.notified();
    tokio::pin!(overflow);

    let mut in_flight_send: Option<InFlightSend<'_>> = None;
    let result = loop {
        if let Some(sending) = in_flight_send.as_mut() {
            tokio::select! {
                biased;
                _ = &mut overflow => {
                    return Ok(close_slow_consumer(socket, capacity));
                }
                sent = sending.as_mut() => {
                    in_flight_send = None;
                    if sent?.is_break() {
                        return Ok(ControlFlow::Break(()));
                    }
                }
                result = &mut command => break result,
            }
        } else {
            tokio::select! {
                biased;
                _ = &mut overflow => {
                    return Ok(close_slow_consumer(socket, capacity));
                }
                Some(frame) = bounded_rx.recv() => {
                    in_flight_send = Some(Box::pin(send_bytes(socket, runtime, frame.bytes)));
                }
                result = &mut command => break result,
            }
        }
    };

    if let Some(sending) = in_flight_send
        && await_send_or_overflow(sending, socket, capacity, overflow.as_mut())
            .await?
            .is_break()
    {
        return Ok(ControlFlow::Break(()));
    }

    loop {
        tokio::select! {
            biased;
            _ = &mut overflow => {
                return Ok(close_slow_consumer(socket, capacity));
            }
            maybe_frame = bounded_rx.recv() => match maybe_frame {
                Some(frame) => {
                    if await_send_or_overflow(
                        send_bytes(socket, runtime, frame.bytes),
                        socket,
                        capacity,
                        overflow.as_mut(),
                    )
                    .await?
                    .is_break()
                    {
                        return Ok(ControlFlow::Break(()));
                    }
                }
                None => break,
            }
        }
    }

    if overflowed.load(Ordering::Acquire) {
        return Ok(close_slow_consumer(socket, capacity));
    }
    Ok(ControlFlow::Continue(result))
}

async fn await_send_or_overflow(
    send: impl Future<Output = Result<ControlFlow<()>, AppErr>>,
    socket: &Ws,
    capacity: usize,
    mut overflow: Pin<&mut impl Future<Output = ()>>,
) -> Result<ControlFlow<()>, AppErr> {
    tokio::select! {
        biased;
        _ = &mut overflow => {
            let _ = close_slow_consumer::<()>(socket, capacity);
            Ok(ControlFlow::Break(()))
        }
        sent = send => sent,
    }
}

fn close_slow_consumer<T>(socket: &Ws, capacity: usize) -> ControlFlow<(), T> {
    tracing::warn!(
        target: "kxed::livecell",
        capacity,
        reason = "slow_append_frame_consumer",
        "livecell websocket closed: append_html frame buffer full"
    );
    let _ = socket.close();
    ControlFlow::Break(())
}

#[cfg(test)]
#[path = "appended_tests.rs"]
mod appended_tests;
