//! plugin 托管的 relay 循环与平滑停止。状态机见 SYNC.md。

use super::SyncRelay;
use crate::outbox::{ManagedRoundOutcome, run_managed_relay_loop, surrender_with_deadline};
use crate::search::IndexWriter;
use crate::search::sync::sql::now_ms;
use crate::search::sync::store::SearchSyncStore;
use kxed_core::plugin::{BackgroundDrain, PluginResult, PluginStopToken};
use kxed_utils::log_gate::LogWindow;
use std::future::Future;
use std::sync::{Arc, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

impl<E: IndexWriter> SyncRelay<E> {
    /// stop 之后进行中的一轮最多运行到 `round`，之后放弃；交还本 relay 仍持有的租约最多等到 `release`，超时的行在租约到期后被重领。未设置时一轮以本轮截止时间为界，交还以四分之一租约为界。
    /// `SearchPlugin` 在 drain 中按退出预算设置。
    pub fn stop_by(&self, round: Instant, release: Instant) {
        self.stop_gate.stop_by(round, release);
    }

    /// plugin 托管的循环：默认使用独立 `BackgroundDrain`，供测试与手工托管调用。
    pub async fn run(self: Arc<Self>, stop: PluginStopToken) -> PluginResult {
        self.run_with_drain(stop, BackgroundDrain::new()).await
    }

    /// plugin 托管的循环：响应 `/drain/tasks` 暂停/恢复与本地/Redis 跨进程唤醒，批满立即续跑，停机时交还租约。
    pub async fn run_with_drain(
        self: Arc<Self>,
        stop: PluginStopToken,
        drain: BackgroundDrain,
    ) -> PluginResult {
        static FAILED: LogWindow = LogWindow::default_window();
        let policy = self.settings().relay_policy();
        let relay_loop = run_managed_relay_loop(
            "search sync",
            policy,
            &stop,
            &drain,
            &self.stop_gate,
            &FAILED,
            |started| (self.next_token(), started, Vec::<i64>::new()),
            |(token, started, kept)| {
                let relay = Arc::clone(&self);
                let started_at = *started;
                Box::pin(async move {
                    let report = relay.round(token.as_str(), started_at, kept).await?;
                    if report.abandoned > 0 {
                        relay.hold(token.clone(), started_at, std::mem::take(kept));
                    }
                    Ok::<_, crate::search::SearchError>(if report.stalled() {
                        ManagedRoundOutcome::Stalled
                    } else if report.claimed >= u64::from(policy.batch_size) {
                        ManagedRoundOutcome::Busy
                    } else {
                        ManagedRoundOutcome::Idle
                    })
                })
            },
            |(token, started, kept)| {
                self.hold(token, started, kept);
            },
            |(token, started, kept)| {
                self.hold(token, started, kept);
                async {}
            },
            || self.search.woken(),
        );
        let bridge = self.search.wakeup().run_subscriber_bridge(stop.clone());
        tokio::join!(relay_loop, bridge);
        let held = self.take_held();
        let kept: Vec<i64> = held
            .iter()
            .flat_map(|(_, _, ids)| ids.iter().copied())
            .collect();
        let tokens: Vec<String> = held.into_iter().map(|(token, _, _)| token).collect();
        let deadline = self
            .stop_gate
            .wait_release_deadline(Instant::now() + policy.release_fallback());
        surrender_by(self.store.as_ref(), &tokens, &kept, deadline).await;
        Ok(())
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
        surrender_by(self.store.as_ref(), tokens, kept, deadline).await;
    }

    /// 收到停止指令后拒绝手动推进领取，避免进程退出前产生新的占用租约。
    pub(in crate::search::sync) fn stopping(&self) -> bool {
        self.stop_gate.is_stopping()
    }
}

/// 单条语句交还全部令牌并受 `deadline` 约束；交还超时或失败的行待租约到期后自动释放。
async fn surrender_by(
    store: &dyn SearchSyncStore,
    tokens: &[String],
    kept: &[i64],
    deadline: impl Future<Output = ()>,
) {
    if tokens.is_empty() {
        return;
    }
    static GATE: LogWindow = LogWindow::default_window();
    surrender_with_deadline(
        store.surrender(tokens, kept, now_ms()),
        deadline,
        &GATE,
        "search sync",
    )
    .await;
}

/// 手动推进的一轮被调用方丢弃（HTTP 连接取消、Task drain 到期）时交还本轮租约并退还尝试次数，与托管循环停止时一致；正常结束的一轮先 `settle`，保留放弃写入时有意持有的租约。
/// `kept` 由这一轮填入请求已发出但超时的行，交还时排除。
pub(super) struct RoundClaim {
    store: Option<Arc<dyn SearchSyncStore>>,
    token: String,
    within: Duration,
    pub(super) kept: Vec<i64>,
}

impl RoundClaim {
    pub(super) fn new(store: Arc<dyn SearchSyncStore>, token: String, within: Duration) -> Self {
        Self {
            store: Some(store),
            token,
            within,
            kept: Vec::new(),
        }
    }

    pub(super) fn settle(mut self) {
        self.store = None;
    }
}

impl Drop for RoundClaim {
    fn drop(&mut self) {
        let Some(store) = self.store.take() else {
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
            surrender_by(store.as_ref(), &tokens, &kept, deadline).await;
        });
    }
}
