use super::{
    ask_charge, outbound_charge, reader, writer, AppPermit, AskLanes, CloseReason, CreditLease,
    CreditReturn, PeerHello, QueuedAck, QueuedReply, RemoteAskRegistry, ReplyPermit, Session,
    SessionFailureHook,
};
use crate::ask_table::{AckTable, AskTable};
use crate::budget::{Budgeted, ByteBudget};
use crate::codec::{WireFrame, MAX_REPLY_FRAME};
use crate::inbound::InboundTracker;
use crate::metrics::Metrics;
use crate::types::{
    AckErr, AskErr, MailboxHandler, Reject, ACK_BATCH_IDS, APP_INBOUND, CTRL_Q, INITIAL_CREDIT,
    REPLY_Q, SESSION_APP_BYTES,
};
use crate::TaskAdmissionGates;
use flume::{bounded, TrySendError};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, OnceLock};
use tokio::net::TcpStream;
use tokio::sync::{Notify, Semaphore};

impl Session {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn start(
        peer: PeerHello,
        stream: TcpStream,
        handler: Arc<dyn MailboxHandler>,
        accepting: Arc<dyn Fn(u16) -> bool + Send + Sync>,
        inbound: InboundTracker,
        asks: Arc<AskTable>,
        acks: Arc<AckTable>,
        metrics: Arc<Metrics>,
        ask_handlers: Arc<Semaphore>,
        failure_hook: SessionFailureHook,
        shape_mismatch: Box<[u64]>,
    ) -> Arc<Self> {
        let _ = stream.set_nodelay(true);
        let (app_tx, app_rx) = bounded::<Budgeted<WireFrame>>(APP_INBOUND);
        let (reply_tx, reply_rx) = bounded::<QueuedReply>(REPLY_Q);
        // 一个 queue entry 对应一个 ack id，正好是 32 个最大尺寸的 AckBatch frame。
        let (ack_tx, ack_rx) = bounded::<QueuedAck>(CTRL_Q * ACK_BATCH_IDS);
        let (cancel_tx, cancel_rx) = bounded::<u128>(crate::types::ASK_SLOTS);
        let session = Arc::new(Self {
            peer: peer.node,
            generation: peer.generation,
            capabilities: peer.capabilities,
            outbound_credit: AtomicU32::new(0),
            app_tx: Mutex::new(Some(app_tx)),
            reply_tx: Mutex::new(Some(reply_tx)),
            ack_tx: Mutex::new(Some(ack_tx)),
            cancel_tx: Mutex::new(Some(cancel_tx)),
            control_notify: Notify::new(),
            credit_return: CreditReturn::new(),
            pause_app: AtomicBool::new(false),
            peer_accepting: AtomicBool::new(true),
            peer_departed: AtomicBool::new(false),
            departure_pending: AtomicBool::new(false),
            departure_done: Notify::new(),
            departure_hook: OnceLock::new(),
            peer_task_gates: AtomicU8::new(peer.task_gates.bits()),
            closed: AtomicBool::new(false),
            route_token: OnceLock::new(),
            close_notify: Notify::new(),
            asks,
            acks,
            metrics: metrics.clone(),
            failure_hook,
            accepting,
            inbound,
            outbound_app_budget: ByteBudget::new(SESSION_APP_BYTES),
            inbound_app_budget: ByteBudget::new(SESSION_APP_BYTES),
            reply_slots: Arc::new(Semaphore::new(REPLY_Q)),
            ask_lanes: AskLanes::new(),
            ask_tasks: crate::executor::AskExecutor::default(),
            reply_budget: ByteBudget::new(REPLY_Q * MAX_REPLY_FRAME),
            aborted: AtomicBool::new(false),
            next_task: AtomicU64::new(1),
            tasks: Mutex::new(HashMap::new()),
            remote_asks: Arc::new(RemoteAskRegistry::new(metrics.clone())),
            shape_mismatch,
        });
        let (read, write) = stream.into_split();
        let writer_session = session.clone();
        let writer_task = tokio::spawn(async move {
            writer(writer_session, write, app_rx, reply_rx, ack_rx, cancel_rx).await;
        });
        let reader_session = session.clone();
        let reader_task = tokio::spawn(async move {
            reader(reader_session, read, handler, ask_handlers).await;
        });
        session.register_task("writer", writer_task, false);
        session.register_task("reader", reader_task, true);
        session.release_credit(INITIAL_CREDIT);
        session
    }

    /// 暂停同样要唤醒：consumer 可能在暂停前已挂在 recv 上，醒来后才会重读暂停位。
    pub fn pause_app(&self, pause: bool) {
        self.pause_app.store(pause, Ordering::SeqCst);
        self.close_notify.notify_waiters();
    }

    pub fn outbound_credit(&self) -> u32 {
        self.outbound_credit.load(Ordering::Acquire)
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    pub(crate) fn peer_accepting(&self) -> bool {
        self.peer_accepting.load(Ordering::Acquire)
    }

    pub(crate) fn set_peer_task_gates(&self, gates: TaskAdmissionGates) {
        self.peer_task_gates.store(gates.bits(), Ordering::Release);
    }

    pub(crate) fn peer_task_gates(&self) -> TaskAdmissionGates {
        TaskAdmissionGates::from_bits(self.peer_task_gates.load(Ordering::Acquire))
            .expect("stored peer Task admission gates")
    }

    pub(crate) fn reserve_app(&self, kind: u16, bytes: usize) -> Result<AppPermit<'_>, Reject> {
        self.reserve_charged(outbound_charge(kind, bytes))
    }

    pub(crate) fn reserve_ask(&self, kind: u16, bytes: usize) -> Result<AppPermit<'_>, Reject> {
        self.reserve_charged(ask_charge(kind, bytes))
    }

    fn reserve_charged(&self, (floor, bytes): (u32, usize)) -> Result<AppPermit<'_>, Reject> {
        if self.is_closed() {
            return Err(Reject::Closed);
        }
        if !self.try_take_credit(floor) {
            return Err(Reject::Busy);
        }
        let Some(bytes) = self.outbound_app_budget.try_acquire(bytes) else {
            self.outbound_credit.fetch_add(1, Ordering::Release);
            return Err(Reject::Busy);
        };
        Ok(AppPermit {
            session: self,
            bytes: Some(bytes),
            restore_credit: true,
        })
    }

    #[cfg(test)]
    pub(crate) fn enqueue_app(&self, kind: u16, frame: bytes::Bytes) -> Result<(), Reject> {
        self.enqueue_wire(kind, WireFrame::contiguous(frame))
    }

    pub(crate) fn enqueue_wire(&self, kind: u16, frame: WireFrame) -> Result<(), Reject> {
        self.reserve_app(kind, frame.len())?.enqueue(frame)
    }

    pub(crate) fn close_outbound(&self) {
        self.app_tx.lock().take();
        self.credit_return.wake().notify_waiters();
    }

    fn enqueue_reserved(&self, queued: Budgeted<WireFrame>) -> Result<(), Reject> {
        if self.is_closed() {
            return Err(Reject::Closed);
        }
        let sender = self.app_tx.lock();
        if self.is_closed() {
            return Err(Reject::Closed);
        }
        let result = sender.as_ref().ok_or(Reject::Closed).and_then(|tx| {
            tx.try_send(queued).map_err(|error| match error {
                TrySendError::Full(_) => Reject::Busy,
                TrySendError::Disconnected(_) => Reject::Closed,
            })
        });
        match result {
            Ok(()) => {
                self.credit_return.wake().notify_one();
                Ok(())
            }
            Err(error) => Err(error),
        }
    }

    pub(super) fn try_reserve_reply(&self) -> Result<ReplyPermit, Reject> {
        if self.is_closed() {
            return Err(Reject::Closed);
        }
        let slot = self.reply_slots.clone().try_acquire_owned().map_err(|_| {
            if self.is_closed() {
                Reject::Closed
            } else {
                Reject::Busy
            }
        })?;
        if self.is_closed() {
            return Err(Reject::Closed);
        }
        let bytes = self
            .reply_budget
            .try_acquire(MAX_REPLY_FRAME)
            .ok_or(Reject::Busy)?;
        Ok(ReplyPermit { slot, bytes })
    }

    /// `pause_app` 也用 `close_notify` 唤醒 consumer：被唤醒只说明状态变了，确认已关闭才放弃，
    /// 否则 ack 队列满时的一次暂停切换就会把整条 session 关掉。
    pub(super) async fn queue_ack(&self, id: u128, credit: CreditLease) -> Result<(), ()> {
        let tx = self.ack_tx.lock().as_ref().cloned().ok_or(())?;
        let ack = QueuedAck {
            id,
            _credit: credit,
        };
        let mut send = std::pin::pin!(tx.send_async(ack));
        loop {
            let mut wake = std::pin::pin!(self.close_notify.notified());
            wake.as_mut().enable();
            if self.is_closed() {
                return Err(());
            }
            tokio::select! {
                result = send.as_mut() => {
                    result.map_err(|_| ())?;
                    break;
                }
                _ = wake => {}
            }
        }
        self.credit_return.wake().notify_one();
        Ok(())
    }

    pub(crate) fn queue_ask_cancel(&self, corr: u128) {
        if self.is_closed() {
            return;
        }
        let result = self
            .cancel_tx
            .lock()
            .as_ref()
            .ok_or(TrySendError::Disconnected(corr))
            .and_then(|tx| tx.try_send(corr));
        match result {
            Ok(()) => {
                self.metrics.ask_cancel_sent.fetch_add(1, Ordering::Relaxed);
                self.control_notify.notify_one();
            }
            // 取消是尽力而为：丢一条 cancel 帧只让对端 handler 跑完，
            // 关闭整条 session 会把全部在途 ask/ack 结算成 Interrupted。
            Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => {
                self.metrics
                    .ask_cancel_queue_reject
                    .fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    pub(super) fn release_credit(&self, count: u32) {
        self.credit_return.release(count);
    }

    pub(super) fn take_due_credit(&self) -> Option<u32> {
        self.credit_return.take_due()
    }

    pub(super) fn close_queues(&self, reason: CloseReason) {
        self.set_peer_accepting(false);
        if !self.closed.swap(true, Ordering::AcqRel) {
            self.metrics.record_session_closed(reason);
            tracing::debug!(peer = %self.peer, reason = reason.label(), "fabric session closed");
            self.close_outbound();
            self.reply_slots.close();
            self.ask_lanes.close();
            self.ask_tasks.close();
            self.reply_tx.lock().take();
            self.ack_tx.lock().take();
            self.cancel_tx.lock().take();
            if let Some(route) = self.settle_route() {
                self.asks
                    .fail_session(self.peer, route, AskErr::Interrupted);
                self.acks
                    .fail_session(self.peer, route, AckErr::Interrupted);
            }
            self.credit_return.wake().notify_waiters();
            self.control_notify.notify_waiters();
            self.close_notify.notify_waiters();
            self.departure_done.notify_waiters();
        }
    }

    pub(crate) fn close(&self, reason: CloseReason) {
        self.close_queues(reason);
        for task in self.tasks.lock().values() {
            if task.abort_on_close {
                task.abort.abort();
            }
        }
    }
}

impl ReplyPermit {
    pub(super) fn enqueue(
        self,
        session: &Session,
        frame: WireFrame,
        credit: CreditLease,
    ) -> Result<(), Reject> {
        if frame.len() > MAX_REPLY_FRAME || session.is_closed() {
            return Err(if frame.len() > MAX_REPLY_FRAME {
                Reject::TooLarge
            } else {
                Reject::Closed
            });
        }
        let queued = QueuedReply {
            frame,
            _slot: self.slot,
            _bytes: self.bytes,
            _credit: credit,
        };
        session
            .reply_tx
            .lock()
            .as_ref()
            .ok_or(Reject::Closed)?
            .try_send(queued)
            .map_err(|error| match error {
                TrySendError::Full(_) => Reject::Busy,
                TrySendError::Disconnected(_) => Reject::Closed,
            })?;
        session.credit_return.wake().notify_one();
        Ok(())
    }
}

impl AppPermit<'_> {
    pub(crate) fn enqueue(mut self, frame: WireFrame) -> Result<(), Reject> {
        let permit = self.bytes.take().expect("app byte permit");
        let result = self.session.enqueue_reserved(Budgeted::new(frame, permit));
        if result.is_ok() {
            self.restore_credit = false;
        }
        result
    }
}
