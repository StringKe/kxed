use super::tasks::record_task_failure;
use crate::fabric::budget::Budgeted;
use crate::fabric::executor::{route_tell_contained, AbandonableAsk};
use crate::fabric::handle::{FabricHandle, Inner, LocalMsg};
use crate::fabric::types::{AskError, AskHandlerError, HANDLER_PANIC_PAYLOAD, MAX_PAYLOAD};
use bytes::Bytes;
use flume::Receiver;
use futures_util::stream::FuturesUnordered;
use futures_util::{FutureExt, StreamExt};
use std::sync::atomic::Ordering;
use std::sync::Arc;

/// 一次唤醒最多连续处理的本机消息数：摊薄 select 与唤醒开销，同时让 ask 结算与关闭信号每批至少被检查一次。
const LOCAL_DRAIN_BATCH: usize = 64;

pub(in crate::fabric::handle) async fn local_worker(
    handle: FabricHandle,
    receiver: Receiver<Budgeted<LocalMsg>>,
) {
    let mut ask_futures = FuturesUnordered::new();
    let mut input_open = true;
    // 关闭信号只登记一次：每轮新建 Notified 会反复加锁登记与注销，且处理消息期间的 notify_waiters 会丢失。
    let mut closed = std::pin::pin!(handle.inner.close_notify.notified());
    closed.as_mut().enable();
    loop {
        if !input_open {
            while ask_futures.next().await.is_some() {}
            return;
        }
        tokio::select! {
            message = receiver.recv_async() => match message {
                Ok(message) => {
                    let batch = std::iter::once(message)
                        .chain(receiver.try_iter().take(LOCAL_DRAIN_BATCH - 1));
                    for message in batch {
                        if let Some(ask) = route_local_tell(&handle, message) {
                            ask_futures.push(execute_local_ask(handle.inner.clone(), ask));
                        }
                    }
                }
                Err(_) => input_open = false,
            },
            _ = ask_futures.next(), if !ask_futures.is_empty() => {}
            () = &mut closed => {
                // 关闭信号在全局额度关闭之后发出，等额度的 ask 会立即回 Closed；直接返回会把它们丢给 Interrupted。
                for message in receiver.try_iter() {
                    if matches!(message.item(), LocalMsg::Ask(_, _)) {
                        refuse_local_ask(&handle.inner, message);
                    }
                }
                while ask_futures.next().await.is_some() {}
                return;
            }
        }
    }
}

/// 就地执行 Tell；Ask 原样交回，由调用方放进 ask future 集合。
fn route_local_tell(
    handle: &FabricHandle,
    message: Budgeted<LocalMsg>,
) -> Option<Budgeted<LocalMsg>> {
    if matches!(message.item(), LocalMsg::Ask(_, _)) {
        return Some(message);
    }
    let LocalMsg::Tell(parts, _lease) = message.release() else {
        unreachable!("local mailbox message kind changed")
    };
    route_tell_contained(
        handle.inner.handler.as_ref(),
        parts,
        &handle.inner.metrics,
        None,
    );
    None
}

/// 停机开始后排队中的本机 ask 直接拒绝并返回 `Closed`：宿主已停掉 handler，返回 `Closed` 让调用方按 never-delivered 处理。
async fn execute_local_ask(inner: Arc<Inner>, message: Budgeted<LocalMsg>) {
    let permit = if inner.closed.load(Ordering::Acquire) {
        None
    } else {
        inner
            .ask_handlers
            .clone()
            .acquire_owned()
            .await
            .ok()
            .filter(|_| !inner.closed.load(Ordering::Acquire))
    };
    let Some(permit) = permit else {
        refuse_local_ask(&inner, message);
        return;
    };
    let (message, bytes) = message.into_parts();
    let LocalMsg::Ask(parts, lease) = message else {
        unreachable!("local mailbox message kind changed")
    };
    let handler = inner.handler.clone();
    let asks = inner.asks.clone();
    let failure_inner = inner.clone();
    inner.local_ask_tasks.spawn(
        async move {
            let _resources = (permit, lease, bytes);
            let corr = parts.corr;
            let kind = parts.kind;
            // 首次 poll 前停机时令牌从未登记，fail_unstarted_local 才会按 Closed 结算。
            let Some(abandoned) = asks.local_handler_cancellation(corr) else {
                return;
            };
            let handler_result = tokio::select! {
                biased;
                () = abandoned.cancelled() => return,
                result = std::panic::AssertUnwindSafe(async move {
                    AbandonableAsk::new(kind, handler.on_ask_parts(parts)).await
                })
                .catch_unwind() => result,
            };
            let result = match handler_result {
                Ok(Ok(parts)) => Ok(parts),
                Ok(Err(AskHandlerError::Handler(payload))) if payload.len() <= MAX_PAYLOAD => {
                    Err(AskError::Handler(payload))
                }
                Ok(Err(AskHandlerError::Handler(_))) | Ok(Err(AskHandlerError::TooLarge)) => {
                    Err(AskError::TooLarge)
                }
                Err(_) => {
                    tracing::error!(corr, wire_kind = kind, "fabric local ask handler panicked");
                    Err(AskError::Handler(Bytes::from_static(HANDLER_PANIC_PAYLOAD)))
                }
            };
            asks.complete(corr, result);
        },
        move || {
            record_task_failure(&failure_inner, "Fabric local Ask execution panicked".into());
        },
    );
}

fn refuse_local_ask(inner: &Inner, message: Budgeted<LocalMsg>) {
    let LocalMsg::Ask(parts, _lease) = message.release() else {
        unreachable!("local mailbox message kind changed")
    };
    inner.asks.complete(parts.corr, Err(AskError::Closed));
}
