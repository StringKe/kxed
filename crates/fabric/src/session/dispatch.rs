use super::{
    drop_oldest_inbound, execute_remote_ask, execute_remote_tell, spawn_control_ask,
    try_spawn_remote_ask, RemoteInbound, Session,
};
use crate::budget::Budgeted;
use crate::metrics::InboundDrop;
use crate::types::{is_control_ask_kind, MailboxHandler, Reject};
use flume::{Receiver, Sender, TryRecvError, TrySendError};
use futures_util::stream::FuturesUnordered;
use futures_util::StreamExt;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::sync::Semaphore;

/// 返回 `Some` 表示帧必须交给 consumer 排队。backlog 统计已交给 consumer 但尚未处理完的帧；
/// 只有它为零且未暂停时才能绕过队列，否则直接执行的 Tell 会越过更早的 Tell，Ask 会插到排队 Ask 前面。
/// 控制面 ask 是例外：它不看 backlog，直接取独立额度或回 Busy。
pub(super) fn dispatch_direct(
    session: &Arc<Session>,
    handler: &Arc<dyn MailboxHandler>,
    ask_handlers: &Arc<Semaphore>,
    backlog: &AtomicUsize,
    received: Budgeted<RemoteInbound>,
) -> Option<Budgeted<RemoteInbound>> {
    if session.pause_app.load(Ordering::Acquire) {
        return Some(received);
    }
    if is_control_ask(&received) {
        spawn_control_ask(session, handler, ask_handlers, received);
        return None;
    }
    if backlog.load(Ordering::Acquire) != 0 {
        return Some(received);
    }
    if received.item().is_ask {
        try_spawn_remote_ask(session, handler, ask_handlers, received)
    } else {
        execute_remote_tell(session.as_ref(), handler.as_ref(), received);
        None
    }
}

impl Session {
    /// 空表只有一次长度判断，热路径不为没有声明形状的部署付费。
    pub(crate) fn shape_mismatched(&self, id: u64) -> bool {
        !self.shape_mismatch.is_empty() && self.shape_mismatch.binary_search(&id).is_ok()
    }

    pub(crate) fn has_shape_mismatch(&self) -> bool {
        !self.shape_mismatch.is_empty()
    }

    /// 两端对该 kind 声明了不同形状时拒绝这一帧并计数，发送与入站共用同一口径。
    pub(crate) fn shape_refuses(&self, kind: u16) -> bool {
        let refused = self.shape_mismatched(u64::from(kind));
        if refused {
            self.metrics
                .wire_shape_mismatch
                .fetch_add(1, Ordering::Relaxed);
        }
        refused
    }
}

/// 入站 kind 在交给 handler 解码前的拒绝原因。形状不符是确定的未送达，回 NoRoute 让发送方换 executor；
/// 本机不接纳该 kind 回 Busy。
pub(super) fn kind_refusal(session: &Session, kind: u16) -> Option<Reject> {
    if session.shape_refuses(kind) {
        return Some(Reject::NoRoute);
    }
    (!(session.accepting)(kind)).then_some(Reject::Busy)
}

fn is_control_ask(received: &Budgeted<RemoteInbound>) -> bool {
    let inbound = received.item();
    inbound.is_ask && is_control_ask_kind(inbound.envelope.envelope().kind)
}

pub(super) fn enqueue_inbound(
    session: &Session,
    sender: &Sender<Budgeted<RemoteInbound>>,
    overflow: &Receiver<Budgeted<RemoteInbound>>,
    backlog: &AtomicUsize,
    mut queued: Budgeted<RemoteInbound>,
) -> Result<(), ()> {
    loop {
        match sender.try_send(queued) {
            Ok(()) => return Ok(()),
            Err(TrySendError::Disconnected(_)) => return Err(()),
            Err(TrySendError::Full(returned)) => queued = returned,
        }
        match overflow.try_recv() {
            Ok(dropped) => {
                backlog.fetch_sub(1, Ordering::AcqRel);
                drop_oldest_inbound(session, dropped)?
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => return Err(()),
        }
    }
}

pub(super) async fn consume_inbound(
    session: Arc<Session>,
    receiver: Receiver<Budgeted<RemoteInbound>>,
    handler: Arc<dyn MailboxHandler>,
    ask_handlers: Arc<Semaphore>,
    backlog: Arc<AtomicUsize>,
) {
    let mut ask_futures = FuturesUnordered::new();
    let mut input_open = true;
    loop {
        if session.is_closed() {
            break;
        }
        if !input_open {
            while ask_futures.next().await.is_some() {}
            return;
        }
        let mut wake = std::pin::pin!(session.close_notify.notified());
        let _ = wake.as_mut().enable();
        let paused = session.pause_app.load(Ordering::Acquire) && !session.is_closed();
        // 唤醒先于取帧：暂停与帧同时就绪时必须先重读暂停位；ask_futures 排在取帧前防饥饿。
        tokio::select! {
            biased;
            _ = wake.as_mut() => {
                if session.is_closed() {
                    break;
                }
            }
            Some(()) = ask_futures.next(), if !ask_futures.is_empty() => {
                backlog.fetch_sub(1, Ordering::AcqRel);
            }
            received = receiver.recv_async(), if !paused => match received {
                Ok(received) if is_control_ask(&received) => {
                    spawn_control_ask(&session, &handler, &ask_handlers, received);
                    backlog.fetch_sub(1, Ordering::AcqRel);
                }
                Ok(received) if received.item().is_ask => {
                    ask_futures.push(execute_remote_ask(
                        session.clone(),
                        handler.clone(),
                        ask_handlers.clone(),
                        received,
                    ));
                }
                Ok(received) => {
                    execute_remote_tell(session.as_ref(), handler.as_ref(), received);
                    backlog.fetch_sub(1, Ordering::AcqRel);
                }
                Err(_) => input_open = false,
            },
        }
    }
    let unstarted_asks = ask_futures.len();
    drop(ask_futures);
    drain_closed(&session, handler.as_ref(), &receiver, unstarted_asks).await;
}

/// 关闭时已接纳的帧不能无声消失。对端宣告离开后的 EOF 说明它已按序写完，剩余 Tell 照常同步路由；
/// 其余关闭原因下的帧与全部 Ask 都不再执行，计入 `session_closed`。reader 随关闭退出并释放发送端，
/// 等到通道断开才算取尽，关闭瞬间仍在入队的帧也会被统计。
async fn drain_closed(
    session: &Session,
    handler: &dyn MailboxHandler,
    receiver: &Receiver<Budgeted<RemoteInbound>>,
    unstarted_asks: usize,
) {
    for _ in 0..unstarted_asks {
        session
            .metrics
            .record_inbound_drop(InboundDrop::SessionClosed);
    }
    let deliver_tells = session.peer_departed() && !session.aborted.load(Ordering::Acquire);
    while let Ok(received) = receiver.recv_async().await {
        if deliver_tells && !received.item().is_ask {
            execute_remote_tell(session, handler, received);
        } else {
            session
                .metrics
                .record_inbound_drop(InboundDrop::SessionClosed);
        }
    }
}
