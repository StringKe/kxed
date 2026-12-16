use super::RelayReport;
use crate::notify::channel::Outcome;
use crate::notify::store::outbox::Delivery;
use crate::notify::store::sql::{millis, now_ms};
use crate::notify::store::NotifyStoreBackend;
use crate::notify::{NotifyConfig, NotifyError};
use std::collections::BTreeMap;
use std::time::Duration;

#[cfg(test)]
mod tests;

/// 防止上游畸形 `Retry-After` 把一条 outbox 行冻结过久。
const MAX_RETRY_AFTER: Duration = Duration::from_secs(3_600);

/// 一轮投递的结论，最后一次性落库：删除处理完的行、按 `(退避分组, 错误原因)` 分组退避、移入死信。
#[derive(Default)]
pub(super) struct Settle {
    done: Vec<i64>,
    retry: BTreeMap<(i64, String), Vec<i64>>,
    retry_after: BTreeMap<(i64, String), Vec<i64>>,
    unavailable: BTreeMap<String, Vec<i64>>,
    dead: Vec<(Delivery, String)>,
}

impl Settle {
    /// 尝试次数已到上限的 `Retry` 与 `RetryAfter` 改为死信。
    pub fn record(&mut self, row: Delivery, outcome: Outcome, max: u32, report: &mut RelayReport) {
        let label = match outcome {
            Outcome::Done(label) => {
                self.done.push(row.id);
                match label {
                    "delivered" => report.delivered += 1,
                    "offline" => report.offline += 1,
                    "dropped" => report.dropped += 1,
                    _ => report.unconfirmed += 1,
                }
                label
            }
            Outcome::Unavailable(reason) => {
                self.unavailable.entry(reason).or_default().push(row.id);
                report.unavailable += 1;
                "unavailable"
            }
            Outcome::Retry(error) if row.attempts < i64::from(max) => {
                self.retry
                    .entry((row.attempts, error))
                    .or_default()
                    .push(row.id);
                report.retried += 1;
                "retried"
            }
            Outcome::Retry(error) => {
                let reason = format!("gave up after {} attempts: {error}", row.attempts);
                return self.dead(row, reason);
            }
            Outcome::RetryAfter(delay, reason) if row.attempts < i64::from(max) => {
                let wait_ms = millis(delay.min(MAX_RETRY_AFTER));
                self.retry_after
                    .entry((wait_ms, reason))
                    .or_default()
                    .push(row.id);
                report.retried += 1;
                "retried"
            }
            Outcome::RetryAfter(_, reason) => {
                let reason = format!("gave up after {} attempts: {reason}", row.attempts);
                return self.dead(row, reason);
            }
            Outcome::Uncertain(reason) => {
                let tagged = crate::outbox::format_uncertain_reason(&reason);
                counted(&row.channel, "uncertain");
                self.dead.push((row, tagged));
                return;
            }
            Outcome::Dead(reason) => return self.dead(row, reason),
        };
        counted(&row.channel, label);
    }

    fn dead(&mut self, row: Delivery, reason: String) {
        counted(&row.channel, "failed");
        self.dead.push((row, reason));
    }

    pub fn has_unavailable(&self) -> bool {
        !self.unavailable.is_empty()
    }

    /// 每条语句都带租约令牌：租约到期后被他人接手的行这里改不动，去向由接手者决定。
    pub async fn commit(
        self,
        backend: &dyn NotifyStoreBackend,
        token: &str,
        settings: &NotifyConfig,
        unavailable_backoff: Duration,
        report: &mut RelayReport,
    ) -> Result<(), NotifyError> {
        backend.delete_claimed_outbox(token, &self.done).await?;
        let now = now_ms();
        for ((attempts, error), ids) in &self.retry {
            let attempts = u32::try_from(*attempts).unwrap_or(u32::MAX);
            let retry_at = now.saturating_add(millis(settings.backoff(attempts)));
            backend
                .release_claimed_outbox(token, ids, retry_at, error, false)
                .await?;
        }
        for ((wait_ms, error), ids) in &self.retry_after {
            let retry_at = now.saturating_add(*wait_ms);
            backend
                .release_claimed_outbox(token, ids, retry_at, error, false)
                .await?;
        }
        let unavailable_retry_at = now.saturating_add(millis(unavailable_backoff));
        for (reason, ids) in &self.unavailable {
            backend
                .release_claimed_outbox(token, ids, unavailable_retry_at, reason, true)
                .await?;
        }
        report.dead_lettered += backend
            .move_claimed_to_dead_letter(token, &self.dead)
            .await?;
        Ok(())
    }
}

fn counted(channel: &str, outcome: &'static str) {
    metrics::counter!(
        "kxed_notify_deliveries_total",
        "channel" => channel.to_owned(),
        "outcome" => outcome
    )
    .increment(1);
}
