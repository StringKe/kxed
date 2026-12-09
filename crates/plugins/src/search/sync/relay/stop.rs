//! plugin 托管的 relay 循环与平滑停止。状态机见 SYNC.md。

use super::SyncRelay;
use crate::seaorm::sea_orm::DatabaseConnection;
use kxed_utils::log_gate::LogWindow;
use crate::search::sync::outbox;
use crate::search::sync::sql::now_ms;
use crate::search::IndexWriter;
use kxed_core::plugin::{PluginResult, PluginStopToken};
use std::future::Future;
use std::sync::{Arc, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// stop 之后的两段期限：进行中的一轮最多运行到 `round`，交还租约最多等到 `release`。
#[derive(Clone, Copy, Debug)]
pub(super) struct StopBudget {
    round: Instant,
    release: Instant,
}

impl<E: IndexWriter> SyncRelay<E> {
    /// stop 之后进行中的一轮最多运行到 `round`，之后放弃；交还本 relay 仍持有的租约最多等到 `release`，超时的行在租约到期后被重领。未设置时一轮以本轮截止时间为界，交还以四分之一租约为界。
    /// `SearchPlugin` 在 drain 中按退出预算设置。
    pub fn stop_by(&self, round: Instant, release: Instant) {
        self.stop_deadline.send_replace(Some(StopBudget {
            round,
            release: release.max(round),
        }));
    }

    /// plugin 托管的循环：批满时立即继续，空闲时等待轮询间隔，连续出错或没有批写成功且出现不可达或放弃时按 `backoff(连续失败轮数)` 等待；只在 stop 时返回。
    pub async fn run(self: Arc<Self>, stop: PluginStopToken) -> PluginResult {
        static FAILED: LogWindow = LogWindow::default_window();
        let mut failures = 0_u32;
        while !stop.is_cancelled() {
            let token = self.next_token();
            let started = Instant::now();
            let mut kept = Vec::new();
            let mut round = Box::pin(self.round(&token, started, &mut kept));
            let outcome = tokio::select! {
                biased;
                result = &mut round => Some(result),
                () = self.stop_grace(&stop, started) => None,
            };
            drop(round);
            let busy = match outcome {
                Some(Ok(report)) => {
                    if report.abandoned > 0 {
                        self.hold(token, started, kept);
                    }
                    if report.stalled() {
                        failures = failures.saturating_add(1);
                        false
                    } else {
                        failures = 0;
                        report.claimed >= u64::from(self.settings().batch_size)
                    }
                }
                Some(Err(error)) => {
                    failures = failures.saturating_add(1);
                    if let Some(suppressed) = FAILED.admit_now() {
                        tracing::warn!(error = %error, suppressed, "search sync relay round failed");
                    }
                    self.hold(token, started, kept);
                    false
                }
                None => {
                    tracing::warn!("search sync relay stopped before its round finished");
                    self.hold(token, started, kept);
                    break;
                }
            };
            if busy {
                continue;
            }
            let pause = if failures == 0 {
                self.settings().poll_interval
            } else {
                self.settings().backoff(failures)
            };
            tokio::select! {
                biased;
                () = stop.cancelled() => break,
                () = tokio::time::sleep(pause) => {}
            }
        }
        let held = self.take_held();
        let kept: Vec<i64> = held
            .iter()
            .flat_map(|(_, _, ids)| ids.iter().copied())
            .collect();
        let tokens: Vec<String> = held.into_iter().map(|(token, _, _)| token).collect();
        let deadline = self.release_deadline(Instant::now() + self.settings().lease / 4);
        surrender_by(self.search.database(), &tokens, &kept, deadline).await;
        Ok(())
    }

    /// 空闲时收到 stop 可能早于 drain 调用 `stop_by`：交还与等待发布并行，发布后以 `release` 为界。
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

    pub(super) fn hold(&self, token: String, started: Instant, kept: Vec<i64>) {
        let mut held = self.unexpired_held();
        held.push((token, started, kept));
    }

    fn take_held(&self) -> Vec<(String, Instant, Vec<i64>)> {
        std::mem::take(&mut *self.unexpired_held())
    }

    /// 仅保留一个租约周期内开启的轮次，已到期轮次无需主动交还。
    fn unexpired_held(&self) -> MutexGuard<'_, Vec<(String, Instant, Vec<i64>)>> {
        let lease = self.settings().lease;
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        held.retain(|(_, since, _)| since.elapsed() < lease);
        held
    }

    pub(super) async fn surrender(&self, tokens: &[String], kept: &[i64], until: Instant) {
        let deadline = tokio::time::sleep_until(until.into());
        surrender_by(self.search.database(), tokens, kept, deadline).await;
    }

    /// 收到停止指令后拒绝手动推进领取，避免进程退出前产生新的占用租约。
    pub(in crate::search::sync) fn stopping(&self) -> bool {
        self.stop_deadline.borrow().is_some()
    }
}

/// 单条语句交还全部令牌并受 `deadline` 约束；交还超时或失败的行待租约到期后自动释放。
async fn surrender_by(
    db: &DatabaseConnection,
    tokens: &[String],
    kept: &[i64],
    deadline: impl Future<Output = ()>,
) {
    if tokens.is_empty() {
        return;
    }
    let error = tokio::select! {
        biased;
        result = outbox::surrender(db, tokens, kept, now_ms()) => match result {
            Ok(()) => return,
            Err(error) => error.to_string(),
        },
        () = deadline => "release deadline elapsed".to_owned(),
    };
    static GATE: LogWindow = LogWindow::default_window();
    if let Some(suppressed) = GATE.admit_now() {
        tracing::warn!(error = %error, suppressed, "search sync relay could not release its leases");
    }
}

/// 手动推进的一轮被调用方丢弃（HTTP 连接取消、Task drain 到期）时交还本轮租约并退还尝试次数，与托管循环停止时一致；正常结束的一轮先 `settle`，保留放弃写入时有意持有的租约。
/// `kept` 由这一轮填入请求已发出但超时的行，交还时排除。
pub(super) struct RoundClaim {
    db: Option<Arc<DatabaseConnection>>,
    token: String,
    within: Duration,
    pub(super) kept: Vec<i64>,
}

impl RoundClaim {
    pub(super) fn new(db: Arc<DatabaseConnection>, token: String, within: Duration) -> Self {
        Self {
            db: Some(db),
            token,
            within,
            kept: Vec::new(),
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
        let kept = std::mem::take(&mut self.kept);
        let until = Instant::now() + self.within;
        runtime.spawn(async move {
            let deadline = tokio::time::sleep_until(until.into());
            surrender_by(&db, &tokens, &kept, deadline).await;
        });
    }
}
