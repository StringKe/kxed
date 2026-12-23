//! 一块卡片的一次取数，以及进入页面时逐卡在后台取数：期限、限流与结果交接。

use super::{
    DashboardContract, DashboardFilters, DashboardLoadCtx, ErasedWidget, Reading, WidgetData,
};
use crate::fly::{ResourceError, ResourceErrorKind};
use crate::sdui::{
    ClosureCtx, ComponentEvent, ComponentOperation, Language, MountCtx, RenderSink, TopicMessage,
    ViewState, Viewer, Widget, WidgetChrome, WidgetStatus,
};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{OnceCell, Semaphore};
use tokio::time::{timeout_at, Instant};

/// 整页共享上下文的一次加载结果；`Err(None)` 表示超时，`Err(Some(err))` 表示业务错误。
pub(super) type ContextOutcome = Result<DashboardLoadCtx, Option<ResourceError>>;

/// 一块卡片一次取数的结局：`load` 的结果，或在期限内没有返回。
pub(super) enum Loaded {
    Done(Result<WidgetData<Reading>, ResourceError>),
    TimedOut(Stage),
}

/// 超时那一刻卡在哪一步，只进日志：查询慢、整页上下文慢与排不上名额要改的地方不同。
#[derive(Clone, Copy)]
pub(super) enum Stage {
    Context,
    Queue,
    Load,
}

impl Stage {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Context => "context",
            Self::Queue => "queue",
            Self::Load => "load",
        }
    }
}

/// 取数的结局与耗时；耗时从卡住的那一步开始算。
pub(super) struct Outcome {
    pub(super) loaded: Loaded,
    pub(super) elapsed: Duration,
}

impl Outcome {
    pub(super) fn since(began: Instant, loaded: Loaded) -> Self {
        Self {
            loaded,
            elapsed: began.elapsed(),
        }
    }
}

/// 后台取数的结论放在这里，消息只带卡片序号：类型擦除后的读数不能序列化进 `TopicMessage`。
pub(super) type Arrivals = Arc<Mutex<HashMap<usize, Outcome>>>;

const LOAD_KEY: &str = "$dashboard.load.";

/// 期限从这块卡片真正开始取数时算起；整轮到期后才轮到的卡片不再调用 `load`。
pub(super) async fn fetch(
    widget: &dyn ErasedWidget,
    viewer: &Viewer,
    filters: &DashboardFilters,
    context: &DashboardLoadCtx,
    limit: Duration,
    round: Instant,
) -> Outcome {
    let started = Instant::now();
    if started >= round {
        return Outcome::since(started, Loaded::TimedOut(Stage::Queue));
    }
    let loaded = match timeout_at(
        (started + limit).min(round),
        widget.load(viewer, filters, context),
    )
    .await
    {
        Ok(result) => Loaded::Done(result),
        Err(_) => Loaded::TimedOut(Stage::Load),
    };
    Outcome::since(started, loaded)
}

pub(super) async fn load_context<D: DashboardContract>(
    contract: &D,
    viewer: &Viewer,
    filters: &DashboardFilters,
    round: Instant,
) -> ContextOutcome {
    if Instant::now() >= round {
        return Err(None);
    }
    match timeout_at(round, contract.load_context(viewer, filters)).await {
        Ok(Ok(ctx)) => Ok(ctx),
        Ok(Err(error)) => Err(Some(error)),
        Err(_) => Err(None),
    }
}

/// 每块卡片一个 `load_async`，共用一个 `OnceCell` 确保 `load_context` 整轮只执行一次，并共用一个按 `concurrency` 限流的名额池。
#[allow(clippy::too_many_arguments)]
pub(super) fn schedule<D: DashboardContract>(
    ctx: &mut MountCtx<'_>,
    contract: Arc<D>,
    widgets: Vec<(usize, Arc<dyn ErasedWidget>)>,
    filters: DashboardFilters,
    arrivals: &Arrivals,
    concurrency: usize,
    limit: Duration,
    round: Instant,
) {
    let gate = Arc::new(Semaphore::new(concurrency.max(1)));
    let shared_context: Arc<OnceCell<ContextOutcome>> = Arc::new(OnceCell::new());
    let viewer = ctx.viewer().clone();
    let filters = Arc::new(filters);
    for (index, widget) in widgets {
        let gate = Arc::clone(&gate);
        let contract = Arc::clone(&contract);
        let shared_context = Arc::clone(&shared_context);
        let viewer = viewer.clone();
        let filters = Arc::clone(&filters);
        let arrivals = Arc::clone(arrivals);
        ctx.load_async(format!("{LOAD_KEY}{index}"), async move {
            let began = Instant::now();
            let context = shared_context
                .get_or_init(|| load_context(&*contract, &viewer, &filters, round))
                .await;
            let outcome = match context {
                Ok(context) => match timeout_at(round, gate.acquire_owned()).await {
                    Ok(Ok(_permit)) => {
                        fetch(&*widget, &viewer, &filters, context, limit, round).await
                    }
                    _ => Outcome::since(began, Loaded::TimedOut(Stage::Queue)),
                },
                Err(Some(error)) => Outcome::since(began, Loaded::Done(Err(error.clone()))),
                Err(None) => Outcome::since(began, Loaded::TimedOut(Stage::Context)),
            };
            arrivals
                .lock()
                .expect("Fly dashboard arrivals")
                .insert(index, outcome);
        });
    }
}

/// `schedule` 登记的那一块卡片的序号；别的消息不是卡片取数的结果。
pub(super) fn arrived(message: &TopicMessage) -> Option<usize> {
    if !message.topic.is_empty() {
        return None;
    }
    message.name.strip_prefix(LOAD_KEY)?.parse().ok()
}

pub(super) fn read_failed(error: &ResourceError) -> bool {
    matches!(
        error.kind(),
        ResourceErrorKind::Failed | ResourceErrorKind::Unconfirmed
    )
}

pub(super) fn failure_state(error: &ResourceError, language: &Language) -> ViewState {
    match error.kind() {
        ResourceErrorKind::Denied => ViewState::Forbidden,
        ResourceErrorKind::NotFound => ViewState::NotFound,
        _ if read_failed(error) => ViewState::Error(String::new()),
        _ => ViewState::Error(error.localized_message(language)),
    }
}

pub(super) fn retry_index(event: &ComponentEvent) -> Option<usize> {
    let ComponentOperation::Call { params, .. } = &event.operation else {
        return None;
    };
    match params.first()? {
        Value::Number(number) => number.as_u64(),
        Value::String(text) => text.trim().parse::<u64>().ok(),
        _ => None,
    }
    .and_then(|index| usize::try_from(index).ok())
}

/// 把页面裁决的状态交给 SDUI 外壳，应用的 widget 不必知道状态从哪来。
pub(super) struct Hosted {
    pub inner: Box<dyn Widget>,
    pub status: WidgetStatus,
}

impl Widget for Hosted {
    fn chrome(&self) -> &WidgetChrome {
        self.inner.chrome()
    }

    fn body(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        self.inner.body(ctx, sink);
    }

    fn status(&self, _ctx: &ClosureCtx<'_>) -> Option<WidgetStatus> {
        Some(self.status.clone())
    }

    fn render_skeleton(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) -> bool {
        self.inner.render_skeleton(ctx, sink)
    }
}
