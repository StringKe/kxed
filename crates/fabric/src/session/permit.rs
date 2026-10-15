use super::{ask_charge, outbound_charge, CreditLease, PeerSession, QueuedReply};
use crate::budget::{Budgeted, BytePermit};
use crate::codec::{WireFrame, MAX_REPLY_FRAME};
use crate::types::Reject;
use flume::TrySendError;
use std::sync::atomic::Ordering;
use tokio::sync::OwnedSemaphorePermit;

pub(crate) struct AppPermit<'a> {
    session: &'a PeerSession,
    bytes: Option<BytePermit>,
    restore_credit: bool,
}

pub(super) struct ReplyPermit {
    slot: OwnedSemaphorePermit,
    bytes: BytePermit,
}

impl Drop for AppPermit<'_> {
    fn drop(&mut self) {
        if self.restore_credit {
            self.session.outbound_credit.fetch_add(1, Ordering::Release);
        }
    }
}

impl PeerSession {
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

    pub(crate) fn enqueue_wire(&self, kind: u16, frame: WireFrame) -> Result<(), Reject> {
        self.reserve_app(kind, frame.len())?.enqueue(frame)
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
}

impl ReplyPermit {
    pub(super) fn enqueue(
        self,
        session: &PeerSession,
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
