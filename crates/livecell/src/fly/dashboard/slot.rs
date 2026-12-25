//! 一块卡片在页面上的位置：保存读数与状态，并把一次取数的结局落成页面状态与日志。

use super::fetch::{Loaded, Outcome, failure_state, read_failed};
use super::page::ACTION_RETRY;
use super::{ErasedWidget, Reading, WidgetData};
use crate::fly::{ResourceError, i18n};
use crate::sdui::{ClosureCtx, Language, ViewState, WidgetStatus};
use kxed_utils::log_gate::{DEFAULT_WARN_WINDOW, KeyedLogWindow};
use serde_json::json;
use std::sync::{Arc, LazyLock};

/// 数据源故障时每次进入页面都会走到这里，逐条 warn 会让日志量随页面打开速率增长；按页面与卡片分桶，一张慢卡不盖住另一张。
static LOAD_FAILURES: LazyLock<KeyedLogWindow<(&'static str, usize)>> =
    LazyLock::new(|| KeyedLogWindow::new(DEFAULT_WARN_WINDOW));

pub(super) struct Slot {
    pub(super) widget: Arc<dyn ErasedWidget>,
    pub(super) data: Option<Reading>,
    pub(super) status: WidgetStatus,
    /// 进入页面时排了后台取数、结果还没写入；刷新或重试先写入时，晚到的后台结果作废。
    pub(super) awaiting: bool,
}

impl Slot {
    /// 刷新时依赖暂时故障或超时只把上一次的读数标成过期；无权与不存在是终局，读数随之撤下。
    /// `dashboard` 是页面契约的类型名，带着应用的 crate 名，日志靠它和卡片标题定位。
    pub(super) fn settle(
        &mut self,
        outcome: Outcome,
        language: &Language,
        dashboard: &'static str,
        index: usize,
    ) {
        let (error, timed_out) = match outcome.loaded {
            Loaded::Done(Ok(WidgetData {
                value,
                updated_at,
                stale,
            })) => {
                let state = if value.is_some() {
                    ViewState::Ready
                } else {
                    ViewState::Empty
                };
                self.data = value;
                let status = WidgetStatus::new(state).with_stale(stale);
                self.status = match updated_at {
                    Some(time) => status.with_updated_at(time),
                    None => status,
                };
                return;
            }
            Loaded::Done(Err(error)) => (error, None),
            Loaded::TimedOut(stage) => (
                ResourceError::failed("Dashboard widget load timed out"),
                Some(stage),
            ),
        };
        if read_failed(&error) {
            if let Some(suppressed) =
                LOAD_FAILURES.admit((dashboard, index), std::time::Instant::now())
            {
                let widget = self.widget.build(None);
                tracing::warn!(
                    target: "kxed::livecell",
                    dashboard,
                    widget = widget.chrome().heading_text(&ClosureCtx::empty()),
                    index,
                    elapsed_ms = outcome.elapsed.as_millis() as u64,
                    timed_out_in = timed_out.map(|stage| stage.as_str()),
                    %error,
                    suppressed,
                    "Fly dashboard widget failed to load"
                );
            }
            if self.status.state == ViewState::Ready {
                self.status.stale = true;
                return;
            }
        }
        self.data = None;
        let state = if timed_out.is_some() {
            ViewState::Error(i18n::text(language, "fly-dashboard-timeout", &[]))
        } else {
            failure_state(&error, language)
        };
        self.status = match state {
            ViewState::Error(_) => {
                WidgetStatus::new(state).with_retry(ACTION_RETRY, vec![json!(index)])
            }
            state => WidgetStatus::new(state),
        };
    }
}
