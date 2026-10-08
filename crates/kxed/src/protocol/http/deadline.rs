use super::handler_deadline::HandlerClock;
use crate::runtime::{HttpTimeouts, HTTP_BODY_BUDGET_UNIT};
use axum::body::{Body, HttpBody};
use bytes::Bytes;
use http_body::{Frame, SizeHint};
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::Sleep;

pub(super) const BODY_BUDGET_EXHAUSTED: &str =
    "HTTP request bodies in flight exceed server.http.max_in_flight_body_bytes";

/// 读请求体失败的框架原因。各 handler 对读 body 失败的映射不同（axum extractor 回 400），
/// 记下原因后由准入层统一改写成 408、413 或 503。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BodyFault {
    TimedOut = 1,
    TooLarge = 2,
    /// 流式 gRPC 的单条消息超过 `server.http.grpc.max_message_bytes`。
    MessageTooLarge = 3,
    /// 全进程已读入的请求体合计达到 `server.http.max_in_flight_body_bytes`。
    BudgetExhausted = 4,
}

/// 读入的字节在 extractor 缓冲后由 handler 持有，预算 permit 因此挂在这个共享单元上，
/// 直到请求体与准入层都释放它，而不是随请求体流读完就归还。
#[derive(Default)]
pub(crate) struct BodyFaultCell {
    fault: AtomicU8,
    retained: parking_lot::Mutex<Option<OwnedSemaphorePermit>>,
}

impl BodyFaultCell {
    pub(super) fn record(&self, fault: BodyFault) {
        let _ = self
            .fault
            .compare_exchange(0, fault as u8, Ordering::AcqRel, Ordering::Acquire);
    }

    pub(crate) fn get(&self) -> Option<BodyFault> {
        match self.fault.load(Ordering::Acquire) {
            1 => Some(BodyFault::TimedOut),
            2 => Some(BodyFault::TooLarge),
            3 => Some(BodyFault::MessageTooLarge),
            4 => Some(BodyFault::BudgetExhausted),
            _ => None,
        }
    }

    fn retain(&self, permit: OwnedSemaphorePermit) {
        let mut retained = self.retained.lock();
        match retained.as_mut() {
            Some(held) => held.merge(permit),
            None => *retained = Some(permit),
        }
    }
}

/// handler 读请求体期间一直占着 request permit：空闲时限约束逐帧的停顿，总时限约束
/// 每帧都卡在空闲时限内的涓流发送。计时从 handler 第一次读取开始，不读 body 的 handler 不受约束。
/// 字节上限覆盖直接读 `Body` 流的 handler，extractor 另由 `DefaultBodyLimit` 约束。
pub(crate) struct DeadlineBody {
    inner: Body,
    timeouts: HttpTimeouts,
    max_bytes: u64,
    received: u64,
    /// 流式 gRPC 不计累计字节，没有预算。
    budget: Option<Arc<Semaphore>>,
    reserved_units: u64,
    idle: Option<Pin<Box<Sleep>>>,
    total: Option<Pin<Box<Sleep>>>,
    fault: Arc<BodyFaultCell>,
    clock: Arc<HandlerClock>,
}

impl DeadlineBody {
    pub(crate) fn new(
        inner: Body,
        timeouts: HttpTimeouts,
        max_bytes: usize,
        budget: Option<Arc<Semaphore>>,
        fault: Arc<BodyFaultCell>,
        clock: Arc<HandlerClock>,
    ) -> Self {
        Self {
            inner,
            timeouts,
            max_bytes: max_bytes as u64,
            received: 0,
            budget,
            reserved_units: 0,
            idle: None,
            total: None,
            fault,
            clock,
        }
    }

    /// 已读入字节按 `HTTP_BODY_BUDGET_UNIT` 向上取整预留，不足时这一帧不交给 handler。
    fn reserve(&mut self) -> bool {
        let Some(budget) = &self.budget else {
            return true;
        };
        let needed = self.received.div_ceil(HTTP_BODY_BUDGET_UNIT as u64);
        if needed <= self.reserved_units {
            return true;
        }
        let Ok(more) = u32::try_from(needed - self.reserved_units) else {
            return false;
        };
        match budget.clone().try_acquire_many_owned(more) {
            Ok(permit) => {
                self.fault.retain(permit);
                self.reserved_units = needed;
                true
            }
            Err(_) => false,
        }
    }

    fn fail(&mut self, fault: BodyFault) -> Poll<Option<Result<Frame<Bytes>, axum::Error>>> {
        self.clock.body_ready();
        self.fault.record(fault);
        self.idle = None;
        self.total = None;
        let error = match fault {
            BodyFault::TimedOut => io::Error::new(
                io::ErrorKind::TimedOut,
                "HTTP request body was not received before the read deadline",
            ),
            BodyFault::TooLarge | BodyFault::MessageTooLarge => io::Error::new(
                io::ErrorKind::InvalidData,
                "HTTP request body exceeds server.http.max_body_bytes",
            ),
            BodyFault::BudgetExhausted => io::Error::other(BODY_BUDGET_EXHAUSTED),
        };
        Poll::Ready(Some(Err(axum::Error::new(error))))
    }
}

impl HttpBody for DeadlineBody {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        let this = self.get_mut();
        if let Some(fault) = this.fault.get() {
            return this.fail(fault);
        }
        let total = armed(&mut this.total, this.timeouts.body_total);
        if total.as_mut().poll(context).is_ready() {
            return this.fail(BodyFault::TimedOut);
        }
        match Pin::new(&mut this.inner).poll_frame(context) {
            Poll::Pending => this.clock.body_pending(),
            Poll::Ready(frame) => {
                this.clock.body_ready();
                this.idle = None;
                if let Some(data) = frame
                    .as_ref()
                    .and_then(|frame| frame.as_ref().ok()?.data_ref())
                {
                    this.received = this.received.saturating_add(data.len() as u64);
                    if this.received > this.max_bytes {
                        return this.fail(BodyFault::TooLarge);
                    }
                    if !this.reserve() {
                        return this.fail(BodyFault::BudgetExhausted);
                    }
                }
                if frame.is_none() {
                    this.total = None;
                }
                return Poll::Ready(frame);
            }
        }
        let idle = armed(&mut this.idle, this.timeouts.body_idle);
        if idle.as_mut().poll(context).is_ready() {
            return this.fail(BodyFault::TimedOut);
        }
        Poll::Pending
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}

impl Drop for DeadlineBody {
    fn drop(&mut self) {
        self.clock.body_ready();
    }
}

pub(super) fn armed(slot: &mut Option<Pin<Box<Sleep>>>, timeout: Duration) -> &mut Pin<Box<Sleep>> {
    slot.get_or_insert_with(|| Box::pin(tokio::time::sleep(timeout)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 已读入的请求体在释放前一直占着进程预算，下一个请求体拿不到超出的部分；释放后预算全部归还。
    #[tokio::test]
    async fn request_bodies_share_one_process_budget_until_released() {
        let budget = Arc::new(Semaphore::new(3));
        let body = |fault: &Arc<BodyFaultCell>| {
            let chunks = (0..2).map(|_| Ok::<_, io::Error>(vec![0_u8; HTTP_BODY_BUDGET_UNIT]));
            Body::new(DeadlineBody::new(
                Body::from_stream(futures_util::stream::iter(chunks)),
                HttpTimeouts::DEFAULT,
                usize::MAX,
                Some(budget.clone()),
                fault.clone(),
                HandlerClock::new(),
            ))
        };
        let first = Arc::new(BodyFaultCell::default());
        let read = axum::body::to_bytes(body(&first), usize::MAX).await;
        assert_eq!(
            read.expect("within the budget").len(),
            2 * HTTP_BODY_BUDGET_UNIT
        );
        assert_eq!(budget.available_permits(), 1);

        let second = Arc::new(BodyFaultCell::default());
        assert!(axum::body::to_bytes(body(&second), usize::MAX)
            .await
            .is_err());
        assert_eq!(second.get(), Some(BodyFault::BudgetExhausted));

        drop((first, second));
        assert_eq!(budget.available_permits(), 3);
    }
}
