use kxed_bench::histogram::Histogram;
use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(crate) type CallFuture<'a> = Pin<Box<dyn Future<Output = Result<Outcome, String>> + Send + 'a>>;
pub(crate) type OpenFuture = Pin<Box<dyn Future<Output = Result<Box<dyn Client>, String>> + Send>>;
pub(crate) type StopFuture = Pin<Box<dyn Future<Output = Result<(), String>> + Send>>;
pub(crate) type SetupFuture = Pin<Box<dyn Future<Output = Result<Target, String>> + Send>>;

pub(crate) enum Outcome {
    Accepted,
    /// 被测系统以显式有界拒绝回应（Busy、429、Overloaded 等），不是错误。
    Rejected,
}

/// 一条客户端：一个连接或一个调用者，`call` 在其上串行完成一次操作并校验结果。
pub(crate) trait Client: Send {
    fn call(&mut self) -> CallFuture<'_>;
}

/// 被测对象。`extras` 在测量结束后读取面特有的计数（如扇出送达数、morph 字节），`stop` 关闭服务端。
pub(crate) struct Target {
    pub open: Arc<dyn Fn() -> OpenFuture + Send + Sync>,
    pub extras: Box<dyn Fn() -> BTreeMap<String, f64> + Send>,
    pub stop: StopFuture,
}

impl Target {
    pub fn new(open: impl Fn() -> OpenFuture + Send + Sync + 'static, stop: StopFuture) -> Self {
        Self {
            open: Arc::new(open),
            extras: Box::new(BTreeMap::new),
            stop,
        }
    }

    pub fn with_extras(
        mut self,
        extras: impl Fn() -> BTreeMap<String, f64> + Send + 'static,
    ) -> Self {
        self.extras = Box::new(extras);
        self
    }
}

const ERROR_BACKOFF: Duration = Duration::from_millis(1);

#[derive(Default)]
pub(crate) struct Tally {
    pub accepted: u64,
    pub rejected: u64,
    pub errors: u64,
    pub missed: u64,
    pub first_error: Option<String>,
    pub histogram: Arc<Histogram>,
}

impl Tally {
    fn absorb(&mut self, other: Tally) {
        self.accepted += other.accepted;
        self.rejected += other.rejected;
        self.errors += other.errors;
        self.missed += other.missed;
        if self.first_error.is_none() {
            self.first_error = other.first_error;
        }
    }
}

/// `rate` 为 `None` 时每条客户端背靠背发送（闭环）；为 `Some(r)` 时按总速率 r 均分到各客户端的计划时刻发送（开环），
/// 延迟从计划时刻起算，落后的计划不跳过，窗口结束时仍未发出的计为 `missed`。
pub(crate) async fn drive(
    clients: Vec<Box<dyn Client>>,
    rate: Option<f64>,
    window: Duration,
) -> (Vec<Box<dyn Client>>, Tally) {
    let histogram = Arc::new(Histogram::new());
    let count = clients.len().max(1) as f64;
    let started = Instant::now();
    let deadline = started + window;
    let mut tasks = Vec::with_capacity(clients.len());
    for (index, mut client) in clients.into_iter().enumerate() {
        let histogram = histogram.clone();
        let interval = rate.map(|rate| Duration::from_secs_f64(count / rate));
        let offset = interval.map(|interval| interval.mul_f64(index as f64 / count));
        tasks.push(tokio::spawn(async move {
            let mut tally = Tally::default();
            let mut sequence = 0u32;
            loop {
                let intended = match (interval, offset) {
                    (Some(interval), Some(offset)) => started + offset + interval * sequence,
                    _ => Instant::now(),
                };
                if intended >= deadline {
                    break;
                }
                if let Some(interval) = interval.filter(|_| Instant::now() >= deadline) {
                    let behind = (deadline - intended).as_nanos() / interval.as_nanos().max(1);
                    tally.missed = behind as u64 + 1;
                    break;
                }
                // 定时器粒度是 1ms，闭环或已落后时不能进定时器，否则每条客户端被限在约 1000 次/秒。
                if intended > Instant::now() {
                    tokio::time::sleep_until(intended.into()).await;
                }
                sequence += 1;
                let outcome = client.call().await;
                histogram.record(intended.elapsed());
                match outcome {
                    Ok(Outcome::Accepted) => tally.accepted += 1,
                    Ok(Outcome::Rejected) => tally.rejected += 1,
                    Err(error) => {
                        tally.errors += 1;
                        tally.first_error.get_or_insert(error);
                        tokio::time::sleep(ERROR_BACKOFF).await;
                    }
                }
            }
            (client, tally)
        }));
    }
    let mut returned = Vec::with_capacity(tasks.len());
    let mut total = Tally {
        histogram,
        ..Tally::default()
    };
    for task in tasks {
        match task.await {
            Ok((client, tally)) => {
                returned.push(client);
                total.absorb(tally);
            }
            Err(error) => {
                total.errors += 1;
                total
                    .first_error
                    .get_or_insert(format!("client task: {error}"));
            }
        }
    }
    (returned, total)
}
