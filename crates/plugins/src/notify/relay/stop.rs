//! plugin 托管的 relay 循环与平滑停止：停机时给进行中的一轮一段宽限，随后交还它仍持有的行。

use super::NotifyRelay;
use kxed_utils::log_gate::LogWindow;
use crate::notify::store::outbox;
use crate::notify::store::sql::now_ms;
use crate::seaorm::sea_orm::DatabaseConnection;
use kxed_core::plugin::{AppState, PluginResult, PluginStopToken};
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// stop 之后的两段期限：进行中的一轮最多运行到 `round`，交还租约最多等到 `release`。
#[derive(Clone, Copy, Debug)]
pub(super) struct StopBudget {
    round: Instant,
    release: Instant,
}

impl NotifyRelay {
    /// stop 之后进行中的一轮最多运行到 `round`，之后放弃；交还它持有的行最多等到 `release`，超时的行在租约到期后被重领。`NotifyPlugin` 在 drain 中按退出预算设置。
    pub(crate) fn stop_by(&self, round: Instant, release: Instant) {
        self.stop_deadline.send_replace(Some(StopBudget {
            round,
            release: release.max(round),
        }));
    }

    /// 托管循环：批满时立即继续，空闲时等轮询间隔或本进程的新通知，连续出错或投递面不可用时按 `backoff(连续失败轮数)` 等待；只在 stop 时返回。
    pub(crate) async fn run(
        self: Arc<Self>,
        state: AppState,
        stop: PluginStopToken,
    ) -> PluginResult {
        static FAILED: LogWindow = LogWindow::default_window();
        let mut failures = 0_u32;
        while !stop.is_cancelled() {
            let token = self.next_token();
            let started = Instant::now();
            let mut round = Box::pin(self.round(&state, &token, started));
            let outcome = tokio::select! {
                biased;
                result = &mut round => Some(result),
                () = self.stop_grace(&stop, started) => None,
            };
            drop(round);
            let busy = match outcome {
                Some(Ok(report)) if report.stalled() => {
                    failures = failures.saturating_add(1);
                    false
                }
                Some(Ok(report)) => {
                    failures = 0;
                    report.claimed >= u64::from(self.settings.batch_size)
                }
                Some(Err(error)) => {
                    failures = failures.saturating_add(1);
                    if let Some(suppressed) = FAILED.admit_now() {
                        tracing::warn!(error = %error, suppressed, "notify relay round failed");
                    }
                    false
                }
                None => {
                    tracing::warn!("notify relay stopped before its round finished");
                    let fallback = Instant::now() + self.settings.lease_duration / 4;
                    let deadline = self.release_deadline(fallback);
                    surrender_by(self.store.database(), &[token], deadline).await;
                    break;
                }
            };
            if busy {
                continue;
            }
            let pause = match failures {
                0 => self.settings.poll_interval,
                failures => self.settings.backoff(failures),
            };
            // 退避期间不被新通知叫醒：故障中的投递面每来一条通知就重试一轮没有意义。
            tokio::select! {
                biased;
                () = stop.cancelled() => break,
                () = self.store.woken(), if failures == 0 => {}
                () = tokio::time::sleep(pause) => {}
            }
        }
        Ok(())
    }

    /// 空闲时收到 stop 可能早于 drain 调用 `stop_by`：等到期限发布，发布后以 `release` 为界。
    async fn release_deadline(&self, fallback: Instant) {
        let mut published = self.stop_deadline.subscribe();
        let until = tokio::select! {
            biased;
            Ok(budget) = published.wait_for(Option::is_some) => {
                (*budget).map_or(fallback, |budget| budget.release)
            }
            () = tokio::time::sleep_until(fallback.into()) => fallback,
        };
        tokio::time::sleep_until(until.into()).await;
    }

    /// stop 之后才开始计时；宽限取 `stop_by` 与本轮截止时间中较早的一个。
    async fn stop_grace(&self, stop: &PluginStopToken, started: Instant) {
        stop.cancelled().await;
        let fallback = self.round_deadline(started);
        let mut published = self.stop_deadline.subscribe();
        let until = tokio::select! {
            biased;
            Ok(budget) = published.wait_for(Option::is_some) => {
                (*budget).map_or(fallback, |budget| budget.round.min(fallback))
            }
            () = tokio::time::sleep_until(fallback.into()) => fallback,
        };
        tokio::time::sleep_until(until.into()).await;
    }

    pub(super) async fn surrender(&self, tokens: &[String], until: Instant) {
        let deadline = tokio::time::sleep_until(until.into());
        surrender_by(self.store.database(), tokens, deadline).await;
    }

    /// stop 之后手动推进拒绝领取，防止新领取的行在进程退出后停滞一个租约。
    pub(super) fn stopping(&self) -> bool {
        self.stop_deadline.borrow().is_some()
    }
}

/// 一条语句交还全部令牌，并受 `deadline` 约束：慢库不能把退出拖到托管任务超时。
/// 交还失败的行在租约到期后被重领，并保留本次尝试计数。
async fn surrender_by(
    db: &DatabaseConnection,
    tokens: &[String],
    deadline: impl Future<Output = ()>,
) {
    let error = tokio::select! {
        biased;
        result = outbox::surrender(db, tokens, now_ms()) => match result {
            Ok(()) => return,
            Err(error) => error.to_string(),
        },
        () = deadline => "release deadline elapsed".to_owned(),
    };
    static GATE: LogWindow = LogWindow::default_window();
    if let Some(suppressed) = GATE.admit_now() {
        tracing::warn!(error = %error, suppressed, "notify relay could not release its leases");
    }
}

/// 手动推进的一轮被调用方丢弃（HTTP 连接取消、命令被中断）时交还本轮的行并退还尝试次数，与托管循环停止时一致；正常结束的一轮先 `settle`，那时行已经逐条结算。
pub(super) struct RoundClaim {
    db: Option<Arc<DatabaseConnection>>,
    token: String,
    within: Duration,
}

impl RoundClaim {
    pub(super) fn new(db: Arc<DatabaseConnection>, token: String, within: Duration) -> Self {
        Self {
            db: Some(db),
            token,
            within,
        }
    }

    pub(super) fn settle(mut self) {
        self.db = None;
    }
}

impl Drop for RoundClaim {
    fn drop(&mut self) {
        let Some(db) = self.db.take() else {
            return;
        };
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let tokens = [std::mem::take(&mut self.token)];
        let until = Instant::now() + self.within;
        runtime.spawn(async move {
            let deadline = tokio::time::sleep_until(until.into());
            surrender_by(&db, &tokens, deadline).await;
        });
    }
}
