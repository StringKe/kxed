//! 受限 MCP 单请求超时执行器：零额外依赖，超时立即丢弃未完成的查询 future。

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Elapsed;

struct TimerSlot {
    fired: AtomicBool,
    waker: Mutex<Option<Waker>>,
}

impl TimerSlot {
    fn new() -> Self {
        Self {
            fired: AtomicBool::new(false),
            waker: Mutex::new(None),
        }
    }

    fn fire(&self) {
        self.fired.store(true, Ordering::Release);
        if let Some(waker) = self.waker.lock().expect("timer slot lock").take() {
            waker.wake();
        }
    }

    fn register(&self, waker: &Waker) {
        let mut slot = self.waker.lock().expect("timer slot lock");
        *slot = Some(waker.clone());
    }
}

struct TimerEntry {
    deadline: Instant,
    seq: u64,
    slot: Arc<TimerSlot>,
}

impl PartialEq for TimerEntry {
    fn eq(&self, other: &Self) -> bool {
        self.deadline == other.deadline && self.seq == other.seq
    }
}

impl Eq for TimerEntry {}

impl PartialOrd for TimerEntry {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for TimerEntry {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.deadline
            .cmp(&other.deadline)
            .then_with(|| self.seq.cmp(&other.seq))
    }
}

struct TimerWheel {
    queue: Mutex<BinaryHeap<Reverse<TimerEntry>>>,
    notify: Condvar,
    next_seq: AtomicU64,
}

impl TimerWheel {
    fn global() -> &'static Self {
        static WHEEL: OnceLock<TimerWheel> = OnceLock::new();
        WHEEL.get_or_init(|| {
            let wheel = TimerWheel {
                queue: Mutex::new(BinaryHeap::new()),
                notify: Condvar::new(),
                next_seq: AtomicU64::new(1),
            };
            std::thread::Builder::new()
                .name("kxed-mcp-timer".to_owned())
                .spawn(|| TimerWheel::run(Self::global()))
                .expect("spawn kxed-mcp-timer thread");
            wheel
        })
    }

    fn schedule(&self, deadline: Instant, slot: Arc<TimerSlot>) {
        let seq = self.next_seq.fetch_add(1, Ordering::Relaxed);
        let mut queue = self.queue.lock().expect("timer wheel lock");
        let is_earliest = queue
            .peek()
            .is_none_or(|Reverse(entry)| deadline < entry.deadline);
        queue.push(Reverse(TimerEntry {
            deadline,
            seq,
            slot,
        }));
        if is_earliest {
            self.notify.notify_one();
        }
    }

    fn run(&self) {
        let mut queue = self.queue.lock().expect("timer wheel lock");
        loop {
            let now = Instant::now();
            while let Some(Reverse(top)) = queue.peek() {
                if top.deadline <= now {
                    let Reverse(entry) = queue.pop().expect("peeked entry");
                    entry.slot.fire();
                } else {
                    break;
                }
            }
            match queue.peek() {
                Some(Reverse(top)) => {
                    let wait = top.deadline.saturating_duration_since(Instant::now());
                    let (guard, _) = self.notify.wait_timeout(queue, wait).expect("timer wait");
                    queue = guard;
                }
                None => {
                    queue = self.notify.wait(queue).expect("timer wait");
                }
            }
        }
    }
}

struct TimeoutFuture<F> {
    future: Pin<Box<F>>,
    deadline: Instant,
    slot: Arc<TimerSlot>,
    scheduled: bool,
}

impl<F: Future> Future for TimeoutFuture<F> {
    type Output = Result<F::Output, Elapsed>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        if let Poll::Ready(output) = this.future.as_mut().poll(cx) {
            return Poll::Ready(Ok(output));
        }
        if this.slot.fired.load(Ordering::Acquire) || Instant::now() >= this.deadline {
            return Poll::Ready(Err(Elapsed));
        }
        this.slot.register(cx.waker());
        if !this.scheduled {
            this.scheduled = true;
            TimerWheel::global().schedule(this.deadline, Arc::clone(&this.slot));
        }
        if this.slot.fired.load(Ordering::Acquire) || Instant::now() >= this.deadline {
            Poll::Ready(Err(Elapsed))
        } else {
            Poll::Pending
        }
    }
}

pub(crate) async fn run_for<F: Future>(
    duration: Duration,
    future: F,
) -> Result<F::Output, Elapsed> {
    TimeoutFuture {
        future: Box::pin(future),
        deadline: Instant::now() + duration,
        slot: Arc::new(TimerSlot::new()),
        scheduled: false,
    }
    .await
}
