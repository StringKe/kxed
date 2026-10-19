//! outbox relay：按租约领取待投递的行，交给通道投递后统一结算。多个进程各跑一个，靠租约分工。

mod settle;
mod stop;

use crate::channel::{self, Outcome};
use crate::log_gate::LogGate;
use crate::store::outbox::{self, Delivery};
use crate::store::sql::{millis, now_ms};
use crate::store::{NotifyStore, MAX_PURGE_IDS};
use crate::{NotifyConfig, NotifyError, Recipient};
use futures_util::stream::{self, StreamExt};
use kxed_core::plugin::AppState;
use kxed_core::push_spi::InstalledUserPush;
use settle::Settle;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use stop::{RoundClaim, StopBudget};
use tokio::sync::watch;

static RELAY_SEQUENCE: AtomicU64 = AtomicU64::new(0);
const STATUS_INTERVAL: Duration = Duration::from_secs(5);
const PRUNE_INTERVAL: Duration = Duration::from_secs(60);

/// 一轮领取的结果。`released` 是领到但没来得及投递、已交还的行数。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RelayReport {
    pub claimed: u64,
    pub delivered: u64,
    pub offline: u64,
    pub unconfirmed: u64,
    pub retried: u64,
    pub unavailable: u64,
    pub dead_lettered: u64,
    pub released: u64,
}

impl RelayReport {
    /// 领到了行却一条都没处理掉，而且投递面不可用：托管循环据此退避。
    fn stalled(&self) -> bool {
        self.unavailable > 0 && self.delivered + self.offline + self.unconfirmed == 0
    }
}

/// `NotifyPlugin` 托管的 relay。服务进程在后台循环运行它；[`Self::run_once`] 手动推进一轮。
pub struct NotifyRelay {
    store: Arc<NotifyStore>,
    push: Arc<InstalledUserPush>,
    settings: Arc<NotifyConfig>,
    owner: String,
    claims: AtomicU64,
    unavailable_rounds: AtomicU32,
    published: Mutex<Option<Instant>>,
    pruned: Mutex<Option<Instant>>,
    stop_deadline: watch::Sender<Option<StopBudget>>,
}

impl NotifyRelay {
    pub(crate) fn new(
        store: Arc<NotifyStore>,
        push: Arc<InstalledUserPush>,
        settings: Arc<NotifyConfig>,
    ) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        let sequence = RELAY_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        Self {
            store,
            push,
            settings,
            owner: format!("{:x}-{:x}-{sequence}", std::process::id(), nanos),
            claims: AtomicU64::new(0),
            unavailable_rounds: AtomicU32::new(0),
            published: Mutex::new(None),
            pruned: Mutex::new(None),
            stop_deadline: watch::channel(None).0,
        }
    }

    /// 租约令牌的前缀，每个 relay 实例唯一。
    pub fn owner(&self) -> &str {
        &self.owner
    }

    /// 领取并处理一批。`state` 是调用方所在 App 的状态，在线推送按它找连接 runtime。
    /// 数据库错误与调用方取消都交还本轮的行并退还尝试次数；停机开始后返回 `Unavailable`，不再领取。
    pub async fn run_once(&self, state: &AppState) -> Result<RelayReport, NotifyError> {
        if self.stopping() {
            return Err(NotifyError::Unavailable);
        }
        let token = self.next_token();
        let within = self.settings.lease_duration / 4;
        let claim = RoundClaim::new(self.store.database().clone(), token.clone(), within);
        let result = self.round(state, &token, Instant::now()).await;
        claim.settle();
        result
    }

    fn next_token(&self) -> String {
        let claim = self.claims.fetch_add(1, Ordering::Relaxed);
        format!("{}:{claim}", self.owner)
    }

    /// 一轮投递的截止时间：租约开始后四分之三租约。
    fn round_deadline(&self, started: Instant) -> Instant {
        started + self.settings.round_budget()
    }

    /// 数据库语句没有客户端期限，整轮以租约到期为界；超时与数据库错误一样交还本轮的行。
    async fn round(
        &self,
        state: &AppState,
        token: &str,
        started: Instant,
    ) -> Result<RelayReport, NotifyError> {
        let expiry = started + self.settings.lease_duration;
        let delivering = self.claim_and_deliver(state, token, started);
        let result = tokio::time::timeout_at(expiry.into(), delivering)
            .await
            .unwrap_or(Err(NotifyError::Unavailable));
        match &result {
            Ok(_) => {
                metrics::gauge!("kxed_notify_relay_last_success_timestamp_seconds")
                    .set(now_ms() as f64 / 1_000.0);
                self.publish_status().await;
            }
            Err(_) => {
                metrics::counter!("kxed_notify_relay_round_failure_total").increment(1);
                // 数据库错误不是这些通知的失败：交还并退还本次尝试，反复抖动不能把正常通知推向死信。
                let until = Instant::now() + self.settings.lease_duration / 4;
                self.surrender(&[token.to_owned()], until).await;
            }
        }
        result
    }

    async fn claim_and_deliver(
        &self,
        state: &AppState,
        token: &str,
        started: Instant,
    ) -> Result<RelayReport, NotifyError> {
        let db = self.store.database();
        let settings = &*self.settings;
        let now = now_ms();
        let lease_until = now.saturating_add(millis(settings.lease_duration));
        let rows = outbox::claim(&**db, token, now, lease_until, settings.batch_size).await?;
        let mut report = RelayReport {
            claimed: rows.len() as u64,
            ..RelayReport::default()
        };
        let deadline = self.round_deadline(started);
        let mut settle = Settle::default();
        let concurrency = settings.delivery_concurrency as usize;
        let outcomes: Vec<_> = stream::iter(by_recipient(rows))
            .map(|rows| self.deliver_in_order(state, rows, deadline))
            .buffer_unordered(concurrency)
            .collect()
            .await;
        for (row, outcome) in outcomes.into_iter().flatten() {
            match outcome {
                Some(outcome) => settle.record(row, outcome, settings.max_attempts, &mut report),
                None => report.released += 1,
            }
        }
        let backoff = self.unavailable_backoff(settle.has_unavailable());
        settle
            .commit(db, token, settings, backoff, &mut report)
            .await?;
        if report.released > 0 {
            outbox::surrender(&**db, &[token.to_owned()], now_ms()).await?;
        }
        Ok(report)
    }

    /// 一个收件人的行逐条投递，保持发送顺序；截止时还没轮到的行结局为 `None`，由本轮交还。
    async fn deliver_in_order(
        &self,
        state: &AppState,
        rows: Vec<Delivery>,
        deadline: Instant,
    ) -> Vec<(Delivery, Option<Outcome>)> {
        let mut outcomes = Vec::with_capacity(rows.len());
        for row in rows {
            if Instant::now() >= deadline {
                outcomes.push((row, None));
                continue;
            }
            let delivering = channel::deliver(&self.push, state, &row);
            // 通道在截止前没有回话时帧可能已经发出，与 `Unconfirmed` 同样处理。
            let outcome = tokio::time::timeout_at(deadline.into(), delivering)
                .await
                .unwrap_or(Outcome::Done("unconfirmed"));
            outcomes.push((row, Some(outcome)));
        }
        outcomes
    }

    /// 投递面连续不可用的轮数决定退避，有一轮恢复就清零。
    fn unavailable_backoff(&self, unavailable: bool) -> Duration {
        if !unavailable {
            self.unavailable_rounds.store(0, Ordering::Relaxed);
            return self.settings.poll_interval;
        }
        let rounds = self.unavailable_rounds.fetch_add(1, Ordering::Relaxed);
        self.settings.backoff(rounds.saturating_add(1))
    }

    /// 积压 gauge 每 5 秒至多刷新一次；读不到时保持旧值，停滞由轮次失败计数与最近成功时间发现。
    /// 到期死信每分钟删一批，删满一批时下一轮接着删。每个进程都删，删除按 id 幂等，不需要选主。
    async fn publish_status(&self) {
        if due(&self.pruned, PRUNE_INTERVAL) {
            let before = SystemTime::now()
                .checked_sub(self.settings.dead_letter_retention)
                .unwrap_or(UNIX_EPOCH);
            match self.store.prune_dead_letters(before, MAX_PURGE_IDS).await {
                Ok(deleted) if deleted >= MAX_PURGE_IDS as u64 => {
                    *self.pruned.lock().unwrap_or_else(PoisonError::into_inner) = None;
                }
                Ok(_) => {}
                Err(error) => {
                    static FAILED: LogGate = LogGate::new();
                    if let Some(suppressed) = FAILED.admit() {
                        tracing::warn!(error = %error, suppressed, "deleting expired notify dead letters failed");
                    }
                }
            }
        }
        if !due(&self.published, STATUS_INTERVAL) {
            return;
        }
        let Ok(channels) = self.store.backlog().await else {
            return;
        };
        for status in channels {
            let oldest = status.oldest_pending.map_or(0.0, |age| age.as_secs_f64());
            metrics::gauge!("kxed_notify_outbox_pending_rows", "channel" => status.channel.clone())
                .set(status.pending as f64);
            metrics::gauge!("kxed_notify_outbox_oldest_age_seconds", "channel" => status.channel)
                .set(oldest);
        }
    }
}

/// 按收件人分组，组内保持领取顺序；不同收件人之间没有顺序要求，可以并发投递。
fn by_recipient(rows: Vec<Delivery>) -> Vec<Vec<Delivery>> {
    let mut slots: HashMap<Recipient, usize> = HashMap::new();
    let mut groups: Vec<Vec<Delivery>> = Vec::new();
    for row in rows {
        let slot = *slots.entry(row.recipient.clone()).or_insert_with(|| {
            groups.push(Vec::new());
            groups.len() - 1
        });
        groups[slot].push(row);
    }
    groups
}

/// 距上次超过 `interval` 时记下此刻并返回 true。
fn due(last: &Mutex<Option<Instant>>, interval: Duration) -> bool {
    let mut last = last.lock().unwrap_or_else(PoisonError::into_inner);
    if last.is_some_and(|at| at.elapsed() < interval) {
        return false;
    }
    *last = Some(Instant::now());
    true
}
