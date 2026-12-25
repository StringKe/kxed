use super::body_budget::BodyBudget;
use super::handler_deadline::HandlerClock;
use crate::server::{HTTP_BODY_BUDGET_UNIT, HttpTimeouts};
use crate::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use axum::body::{Body, HttpBody};
use bytes::Bytes;
use http_body::{Frame, SizeHint};
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::time::Sleep;

pub(super) const BODY_BUDGET_EXHAUSTED: &str =
    "HTTP request bodies in flight exceed server.http.max_in_flight_body_bytes";

/// 读请求体失败的框架原因。各 handler 对读 body 失败的映射不同（axum extractor 回 400），记下原因后由准入层统一改写成 408、413 或 503。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BodyFault {
    TimedOut = 1,
    TooLarge = 2,
    /// 流式 gRPC 的单条消息超过 `server.http.grpc.max_message_bytes`。
    MessageTooLarge = 3,
    /// 全进程已读入的请求体合计达到 `server.http.max_in_flight_body_bytes`。
    BudgetExhausted = 4,
}

/// 读入的字节在 extractor 缓冲后由 handler 持有，预算单位因此挂在这个共享单元上，直到请求体与准入层都释放它，而不是随请求体流读完就归还。
#[derive(Default)]
pub(crate) struct BodyFaultCell {
    fault: AtomicU8,
    budget: OnceLock<Arc<BodyBudget>>,
    retained: AtomicU64,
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

    fn retain(&self, budget: &Arc<BodyBudget>, units: u64) {
        self.budget.get_or_init(|| budget.clone());
        self.retained.fetch_add(units, Ordering::AcqRel);
    }
}

impl Drop for BodyFaultCell {
    fn drop(&mut self) {
        if let Some(budget) = self.budget.get() {
            budget.release(self.retained.load(Ordering::Relaxed));
        }
    }
}

/// handler 读请求体期间一直占着 request permit：空闲时限约束逐帧的停顿，总时限约束每帧都卡在空闲时限内的涓流发送。计时从 handler 第一次读取开始，不读 body 的 handler 不受约束。
/// 字节上限覆盖直接读 `Body` 流的 handler，extractor 另由 `DefaultBodyLimit` 约束。
pub(crate) struct DeadlineBody {
    inner: Body,
    timeouts: HttpTimeouts,
    max_bytes: u64,
    received: u64,
    /// 流式 gRPC 不计累计字节，没有预算。
    budget: Option<Arc<BodyBudget>>,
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
        budget: Option<Arc<BodyBudget>>,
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
        let more = needed - self.reserved_units;
        if !budget.try_reserve(more) {
            return false;
        }
        self.fault.retain(budget, more);
        self.reserved_units = needed;
        true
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
        let budget = Arc::new(BodyBudget::new(3));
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
        assert_eq!(budget.in_use(), 2);

        let second = Arc::new(BodyFaultCell::default());
        assert!(
            axum::body::to_bytes(body(&second), usize::MAX)
                .await
                .is_err()
        );
        assert_eq!(second.get(), Some(BodyFault::BudgetExhausted));

        drop((first, second));
        assert_eq!(budget.in_use(), 0);
    }
}

#[cfg(all(test, kxed_loom))]
mod loom_model {
    use super::{BodyFault, BodyFaultCell};
    use crate::protocol::http::body_budget::BodyBudget;
    use std::sync::Arc;

    /// 读请求体失败的原因 first-wins：并发记录两种原因后，先记下的那个不会被后到的覆盖。
    /// 只断言「两个原因之一」测不出这件事，改成普通 store 也会通过。
    #[test]
    fn concurrent_faults_keep_the_first_recorded_reason() {
        loom::model(|| {
            let cell = Arc::new(BodyFaultCell::default());
            let workers: Vec<_> = [BodyFault::TimedOut, BodyFault::TooLarge]
                .map(|fault| {
                    let cell = cell.clone();
                    loom::thread::spawn(move || cell.record(fault))
                })
                .into_iter()
                .collect();
            for worker in workers {
                worker.join().unwrap();
            }
            let first = cell.get().expect("some fault was recorded");
            cell.record(match first {
                BodyFault::TimedOut => BodyFault::TooLarge,
                _ => BodyFault::TimedOut,
            });
            assert_eq!(cell.get(), Some(first), "后到的原因不能覆盖先记下的");
        });
    }

    /// 两个线程各预留一份预算再记到 cell 上，Drop 恰好归还两份：少还或多还都会让下一个请求体拿到错的额度。
    #[test]
    fn every_retained_unit_is_released_once_on_drop() {
        loom::model(|| {
            let budget = Arc::new(BodyBudget::new(10));
            let cell = Arc::new(BodyFaultCell::default());
            let workers: Vec<_> = (0..2)
                .map(|_| {
                    let cell = cell.clone();
                    let budget = budget.clone();
                    loom::thread::spawn(move || {
                        assert!(budget.try_reserve(2));
                        cell.retain(&budget, 2);
                    })
                })
                .collect();
            for worker in workers {
                worker.join().unwrap();
            }
            assert_eq!(budget.in_use(), 4);
            drop(cell);
            assert_eq!(budget.in_use(), 0);
        });
    }
}
