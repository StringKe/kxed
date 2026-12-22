//! plugin 托管的 relay 循环与平滑停止：停机时给进行中的一轮一段宽限，随后交还它仍持有的行。

use super::NotifyRelay;
use crate::notify::store::sql::now_ms;
use crate::notify::store::NotifyStoreBackend;
use crate::outbox::{run_managed_relay_loop, surrender_with_deadline, ManagedRoundOutcome};
use kxed_core::plugin::{AppState, BackgroundDrain, PluginResult, PluginStopToken};
use kxed_utils::log_gate::LogWindow;
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

impl NotifyRelay {
    /// stop 之后进行中的一轮最多运行到 `round`，之后放弃；交还它持有的行最多等到 `release`，超时的行在租约到期后被重领。`NotifyPlugin` 在 drain 中按退出预算设置。
    pub(crate) fn stop_by(&self, round: Instant, release: Instant) {
        self.stop_gate.stop_by(round, release);
    }

    /// 托管循环：批满时立即继续，空闲时等轮询间隔、本进程新通知或跨进程 Redis 唤醒，响应 `/drain/tasks` 暂停与恢复；只在 stop 时返回。
    pub(crate) async fn run(
        self: Arc<Self>,
        state: AppState,
        stop: PluginStopToken,
        drain: BackgroundDrain,
    ) -> PluginResult {
        static FAILED: LogWindow = LogWindow::default_window();
        let policy = self.settings.relay_policy();
        let relay_loop = run_managed_relay_loop(
            "notify",
            policy,
            &stop,
            &drain,
            &self.stop_gate,
            &FAILED,
            |started| (self.next_token(), started),
            |(token, started)| {
                let relay = Arc::clone(&self);
                let state = state.clone();
                let token = token.as_str();
                let started = *started;
                Box::pin(async move {
                    let report = relay.round(&state, token, started).await?;
                    Ok::<_, crate::notify::NotifyError>(if report.stalled() {
                        ManagedRoundOutcome::Stalled
                    } else if report.claimed >= u64::from(policy.batch_size) {
                        ManagedRoundOutcome::Busy
                    } else {
                        ManagedRoundOutcome::Idle
                    })
                })
            },
            |_| {},
            |(token, _)| {
                let relay = Arc::clone(&self);
                async move {
                    let fallback = Instant::now() + policy.release_fallback();
                    let deadline = relay.stop_gate.wait_release_deadline(fallback);
                    surrender_by(relay.store.backend().as_ref(), &[token], deadline).await;
                }
            },
            || self.store.woken(),
        );
        let bridge = self.store.wakeup().run_subscriber_bridge(stop.clone());
        tokio::join!(relay_loop, bridge);
        Ok(())
    }

    pub(super) async fn surrender(&self, tokens: &[String], until: Instant) {
        let deadline = tokio::time::sleep_until(until.into());
        surrender_by(self.store.backend().as_ref(), tokens, deadline).await;
    }

    /// stop 之后手动推进拒绝领取，防止新领取的行在进程退出后停滞一个租约。
    pub(super) fn stopping(&self) -> bool {
        self.stop_gate.is_stopping()
    }
}

/// 一条语句交还全部令牌，并受 `deadline` 约束：慢库不能把退出拖到托管任务超时。
/// 交还失败的行在租约到期后被重领，并保留本次尝试计数。
async fn surrender_by(
    backend: &dyn NotifyStoreBackend,
    tokens: &[String],
    deadline: impl Future<Output = ()>,
) {
    static GATE: LogWindow = LogWindow::default_window();
    surrender_with_deadline(
        backend.surrender_outbox(tokens, now_ms()),
        deadline,
        &GATE,
        "notify",
    )
    .await;
}

/// 手动推进的一轮被调用方丢弃（HTTP 连接取消、命令被中断）时交还本轮的行并退还尝试次数，与托管循环停止时一致；正常结束的一轮先 `settle`，那时行已经逐条结算。
pub(super) struct RoundClaim {
    backend: Option<Arc<dyn NotifyStoreBackend>>,
    token: String,
    within: Duration,
}

impl RoundClaim {
    pub(super) fn new(
        backend: Arc<dyn NotifyStoreBackend>,
        token: String,
        within: Duration,
    ) -> Self {
        Self {
            backend: Some(backend),
            token,
            within,
        }
    }

    pub(super) fn settle(mut self) {
        self.backend = None;
    }
}

impl Drop for RoundClaim {
    fn drop(&mut self) {
        let Some(backend) = self.backend.take() else {
            return;
        };
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let tokens = [std::mem::take(&mut self.token)];
        let until = Instant::now() + self.within;
        runtime.spawn(async move {
            let deadline = tokio::time::sleep_until(until.into());
            surrender_by(backend.as_ref(), &tokens, deadline).await;
        });
    }
}
