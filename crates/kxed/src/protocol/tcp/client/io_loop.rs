use std::collections::HashMap;
use std::fmt::Display;
use std::hash::Hash;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use parking_lot::Mutex;
use tokio::sync::{OwnedSemaphorePermit, mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tokio_util::codec::{Decoder, Encoder, FramedRead, FramedWrite};

use super::options::TcpFrameCorrelator;

pub(super) enum WaiterState<Resp> {
    /// 已占位并入队写出，尚未确定是否已写出到对端。
    PendingWrite(oneshot::Sender<Resp>),
    /// 帧已写出到对端，正在等待回包或迟到宽限内的回包。
    AwaitingResponse(oneshot::Sender<Resp>),
    /// 写出前调用方已取消：未写出则直接跳过并清理，已写出则转入宽限回收。
    CancelledBeforeWrite,
    /// 已写出且调用方已取消，在宽限期内保留占位以吸收并丢弃旧回包。
    Abandoned,
}

pub(super) struct WaiterEntry<Resp> {
    pub(super) token: u64,
    pub(super) state: WaiterState<Resp>,
    pub(super) _permit: OwnedSemaphorePermit,
}

pub(super) type WaiterMap<Id, Resp> = Arc<Mutex<HashMap<Id, WaiterEntry<Resp>>>>;

pub(super) enum WriteStatus {
    Sent,
    NotSent,
    WriteError,
}

/// 写循环与单笔关联请求状态机的衔接钩子，保持 `TcpSessionWriter<Req>` 对外泛型不变。
pub(super) trait WriteLifecycle: Send + 'static {
    fn before_write(&self) -> bool;
    fn after_write_ok(&self);
    fn on_not_sent(&self);
}

pub(super) struct WriteCommand<Req> {
    pub(super) request: Req,
    pub(super) status: oneshot::Sender<WriteStatus>,
    pub(super) lifecycle: Option<Box<dyn WriteLifecycle>>,
}

pub(super) fn remove_waiter_if_token<Id: Eq + Hash, Resp>(
    waiters: &WaiterMap<Id, Resp>,
    id: &Id,
    token: u64,
) {
    let mut map = waiters.lock();
    if map.get(id).is_some_and(|entry| entry.token == token) {
        map.remove(id);
    }
}

pub(super) fn spawn_waiter_reaper<Id, Resp>(
    waiters: WaiterMap<Id, Resp>,
    mut alive: watch::Receiver<bool>,
    id: Id,
    token: u64,
    grace: Duration,
) -> JoinHandle<()>
where
    Id: Eq + Hash + Send + 'static,
    Resp: Send + 'static,
{
    tokio::spawn(async move {
        tokio::select! {
            _ = tokio::time::sleep(grace) => {}
            _ = async {
                while *alive.borrow() {
                    if alive.changed().await.is_err() {
                        break;
                    }
                }
            } => {}
        }
        remove_waiter_if_token(&waiters, &id, token);
    })
}

pub(super) fn abandon_or_reap_waiter<Id, Resp>(
    waiters: &WaiterMap<Id, Resp>,
    alive: &watch::Receiver<bool>,
    id: &Id,
    token: u64,
    grace: Duration,
) where
    Id: Eq + Hash + Clone + Send + 'static,
    Resp: Send + 'static,
{
    let should_reap = {
        let mut map = waiters.lock();
        let Some(entry) = map.get_mut(id).filter(|entry| entry.token == token) else {
            return;
        };
        let state = std::mem::replace(&mut entry.state, WaiterState::Abandoned);
        match state {
            WaiterState::PendingWrite(_) => {
                entry.state = WaiterState::CancelledBeforeWrite;
                false
            }
            WaiterState::AwaitingResponse(_) => {
                if grace.is_zero() || !*alive.borrow() {
                    map.remove(id);
                    false
                } else {
                    entry.state = WaiterState::Abandoned;
                    true
                }
            }
            WaiterState::CancelledBeforeWrite => {
                entry.state = WaiterState::CancelledBeforeWrite;
                false
            }
            WaiterState::Abandoned => false,
        }
    };
    if should_reap {
        drop(spawn_waiter_reaper(
            Arc::clone(waiters),
            alive.clone(),
            id.clone(),
            token,
            grace,
        ));
    }
}

pub(super) struct WaiterWriteLifecycle<Id, Resp>
where
    Id: Eq + Hash + Clone + Send + Sync + 'static,
    Resp: Send + 'static,
{
    pub(super) waiters: WaiterMap<Id, Resp>,
    pub(super) alive_tx: Arc<watch::Sender<bool>>,
    pub(super) id: Id,
    pub(super) token: u64,
    pub(super) grace: Duration,
}

impl<Id, Resp> WriteLifecycle for WaiterWriteLifecycle<Id, Resp>
where
    Id: Eq + Hash + Clone + Send + Sync + 'static,
    Resp: Send + 'static,
{
    fn before_write(&self) -> bool {
        let mut map = self.waiters.lock();
        match map.get(&self.id) {
            Some(entry) if entry.token == self.token => {
                if matches!(entry.state, WaiterState::CancelledBeforeWrite) {
                    map.remove(&self.id);
                    false
                } else {
                    true
                }
            }
            _ => false,
        }
    }

    fn after_write_ok(&self) {
        let should_reap = {
            let mut map = self.waiters.lock();
            let Some(entry) = map
                .get_mut(&self.id)
                .filter(|entry| entry.token == self.token)
            else {
                return;
            };
            let state = std::mem::replace(&mut entry.state, WaiterState::Abandoned);
            match state {
                WaiterState::PendingWrite(sender) => {
                    entry.state = WaiterState::AwaitingResponse(sender);
                    false
                }
                WaiterState::CancelledBeforeWrite => {
                    if self.grace.is_zero() || !*self.alive_tx.borrow() {
                        map.remove(&self.id);
                        false
                    } else {
                        entry.state = WaiterState::Abandoned;
                        true
                    }
                }
                WaiterState::AwaitingResponse(sender) => {
                    entry.state = WaiterState::AwaitingResponse(sender);
                    false
                }
                WaiterState::Abandoned => false,
            }
        };
        if should_reap {
            drop(spawn_waiter_reaper(
                Arc::clone(&self.waiters),
                self.alive_tx.subscribe(),
                self.id.clone(),
                self.token,
                self.grace,
            ));
        }
    }

    fn on_not_sent(&self) {
        remove_waiter_if_token(&self.waiters, &self.id, self.token);
    }
}

pub(super) async fn run_read_loop<C, Req, Resp, Id>(
    mut framed: FramedRead<tokio::net::tcp::OwnedReadHalf, C>,
    correlator: Arc<dyn TcpFrameCorrelator<Req, Resp, Id = Id>>,
    waiters: WaiterMap<Id, Resp>,
    push_tx: mpsc::Sender<Resp>,
    alive_tx: Arc<watch::Sender<bool>>,
) where
    C: Decoder<Item = Resp> + Send + 'static,
    <C as Decoder>::Error: Display,
    Req: 'static,
    Resp: Send + 'static,
    Id: Eq + Hash + Clone + Send + Sync + 'static,
{
    while let Some(item) = framed.next().await {
        match item {
            Ok(response) => {
                if let Some(id) = correlator.response_id(&response) {
                    let matched = waiters.lock().remove(&id);
                    if let Some(entry) = matched {
                        match entry.state {
                            WaiterState::PendingWrite(sender)
                            | WaiterState::AwaitingResponse(sender) => {
                                let _ = sender.send(response);
                            }
                            WaiterState::CancelledBeforeWrite | WaiterState::Abandoned => {}
                        }
                        continue;
                    }
                }
                if push_tx.send(response).await.is_err() {
                    break;
                }
            }
            Err(error) => {
                tracing::warn!(error = %error, "tcp client decode failed, closing session");
                break;
            }
        }
    }
    let _ = alive_tx.send(false);
    waiters.lock().clear();
}

pub(super) async fn run_write_loop<C, Req, Resp, Id>(
    mut framed: FramedWrite<tokio::net::tcp::OwnedWriteHalf, C>,
    mut write_rx: mpsc::Receiver<WriteCommand<Req>>,
    alive_tx: Arc<watch::Sender<bool>>,
    waiters: WaiterMap<Id, Resp>,
) where
    C: Encoder<Req> + Send + 'static,
    <C as Encoder<Req>>::Error: Display,
    Id: Eq + Hash + Clone + Send + Sync + 'static,
{
    while let Some(command) = write_rx.recv().await {
        if !*alive_tx.borrow() {
            if let Some(lifecycle) = command.lifecycle.as_ref() {
                lifecycle.on_not_sent();
            }
            let _ = command.status.send(WriteStatus::NotSent);
            continue;
        }
        if let Some(lifecycle) = command.lifecycle.as_ref()
            && !lifecycle.before_write()
        {
            let _ = command.status.send(WriteStatus::NotSent);
            continue;
        }
        match framed.send(command.request).await {
            Ok(()) => {
                if let Some(lifecycle) = command.lifecycle.as_ref() {
                    lifecycle.after_write_ok();
                }
                let _ = command.status.send(WriteStatus::Sent);
            }
            Err(error) => {
                tracing::warn!(error = %error, "tcp client write failed, closing session");
                let _ = command.status.send(WriteStatus::WriteError);
                let _ = alive_tx.send(false);
                waiters.lock().clear();
                break;
            }
        }
    }
    waiters.lock().clear();
}

/// 绑定单次 `submit` 调用的 RAII 守卫：调用方中途取消时按连接宽限规则回收在途窗口并隔离旧回包。
pub(super) struct SubmitGuard<Id, Resp>
where
    Id: Eq + Hash + Clone + Send + 'static,
    Resp: Send + 'static,
{
    pub(super) waiters: WaiterMap<Id, Resp>,
    pub(super) alive: watch::Receiver<bool>,
    pub(super) id: Id,
    pub(super) token: u64,
    pub(super) grace: Duration,
    pub(super) settled: bool,
}

impl<Id, Resp> Drop for SubmitGuard<Id, Resp>
where
    Id: Eq + Hash + Clone + Send + 'static,
    Resp: Send + 'static,
{
    fn drop(&mut self) {
        if !self.settled {
            abandon_or_reap_waiter(&self.waiters, &self.alive, &self.id, self.token, self.grace);
        }
    }
}
