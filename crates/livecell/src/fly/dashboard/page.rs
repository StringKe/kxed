use super::fetch::{self, failure_state, read_failed, retry_index, Arrivals, Hosted, Loaded};
use super::filters::{self, DashboardFilters, ACTION_FILTER_RESET};
use super::{DashboardContract, DashboardLoadCtx, ErasedWidget, Reading, WidgetData};
use crate::fly::{i18n, ResourceError};
use crate::sdui::elements::{HtmlDiv, ToHtml};
use crate::sdui::{
    Action, ComponentEvent, Dashboard, EventCtx, Html, Language, LiveComponent, LiveError,
    LiveResult, MountCtx, MountReason, RenderCtx, ResourcePage, Schema, Style, TopicMessage,
    ViewState, Viewer, WarnWindow, WidgetStatus,
};
use futures_util::stream::{self, StreamExt};
use serde_json::json;
use std::sync::{Arc, LazyLock};
use std::time::Duration;
use tokio::time::Instant;

/// 页头刷新按钮发出的动作：全部卡片按同一个 viewer 重新取数。
pub const ACTION_REFRESH: &str = "$dashboard.refresh";

/// 读取失败的卡片上重试按钮发出的动作，实参是卡片在清单里的序号，只重取这一块。
pub const ACTION_RETRY: &str = "$dashboard.retry";

/// 同一页同时在途的卡片取数缺省上限。按页面计：N 个页面同时进入时约有 N × 4 个取数在途，连接池按这个乘积配置。
pub const WIDGET_LOAD_CONCURRENCY: usize = 4;

/// 每块卡片从开始取数算起的缺省期限。到期还没返回的卡片显示加载超时并带重试，慢卡片不拖住整页。
pub const WIDGET_LOAD_TIMEOUT: Duration = Duration::from_secs(5);

/// 一轮取数（mount、刷新或重试）从开始算起的缺省期限，到期时在途与还没开始的卡片一律显示加载超时。
/// `Panel::dashboard` 注册的页面另以 Livecell `command_timeout` 的一半为上限，刷新与重试因此在命令期限之内回执。
pub const WIDGET_ROUND_TIMEOUT: Duration = Duration::from_secs(10);

/// 数据源故障时每次进入页面都会走到这里，逐条 warn 会让日志量随页面打开速率增长。
static LOAD_FAILURES: LazyLock<WarnWindow> = LazyLock::new(WarnWindow::default);

struct Slot {
    widget: Arc<dyn ErasedWidget>,
    data: Option<Reading>,
    status: WidgetStatus,
    /// 进入页面时排了后台取数、结果还没写入；刷新或重试先写入时，晚到的后台结果作废。
    awaiting: bool,
}

impl Slot {
    /// 刷新时依赖暂时故障或超时只把上一次的读数标成过期；无权与不存在是终局，读数随之撤下。
    fn settle(&mut self, loaded: Loaded, language: &Language, index: usize) {
        let (error, timed_out) = match loaded {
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
            Loaded::Done(Err(error)) => (error, false),
            Loaded::TimedOut => (
                ResourceError::failed("Dashboard widget load timed out"),
                true,
            ),
        };
        if read_failed(&error) {
            if let Some(suppressed) = LOAD_FAILURES.admit() {
                tracing::warn!(
                    target: "kxed::livecell",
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
        let state = if timed_out {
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

/// `Panel::dashboard` 注册的页面组件。进入页面时首屏先出加载态，各卡片在后台取数、取完逐卡写入；
/// 刷新、筛选变更与重试在事件里取数，render 是同步的。
pub struct DashboardPage<D> {
    contract: Arc<D>,
    slots: Vec<Slot>,
    arrivals: Arrivals,
    filters_schema: Option<Schema>,
    default_filters: DashboardFilters,
    filters: DashboardFilters,
    last_context: Option<DashboardLoadCtx>,
    /// `title` 与 `heading` 没有 ctx，名字按 mount 存下的语言取。
    language: Language,
    /// Panel 按 `command_timeout` 给出的一轮取数上限，与 `D::round_timeout()` 取较小的一个。
    round_cap: Duration,
}

impl<D: DashboardContract> DashboardPage<D> {
    pub fn make(contract: D) -> Self {
        let contract = Arc::new(contract);
        let slots = contract
            .widgets()
            .0
            .into_iter()
            .map(|widget| Slot {
                widget: Arc::from(widget),
                data: None,
                status: WidgetStatus::new(ViewState::Loading),
                awaiting: false,
            })
            .collect();
        let filters_schema = contract.filters_schema();
        let default_filters = contract.default_filters();
        let filters = default_filters.clone();
        Self {
            contract,
            slots,
            arrivals: Arrivals::default(),
            filters_schema,
            default_filters,
            filters,
            last_context: None,
            language: Language::default(),
            round_cap: Duration::MAX,
        }
    }

    pub fn current_filters(&self) -> &DashboardFilters {
        &self.filters
    }

    pub(crate) fn round_within(mut self, cap: Duration) -> Self {
        self.round_cap = cap;
        self
    }

    /// 一轮取数的整体期限：`D::round_timeout()` 与 Panel 上限中较小的一个。
    fn round(&self) -> Instant {
        Instant::now() + D::round_timeout().min(self.round_cap)
    }

    /// 选中的卡片按 `D::load_concurrency()` 限流、不保序地取数；整轮先调用一次 `D::load_context` 并共享给全部卡片。
    async fn load(&mut self, viewer: &Viewer, picked: Vec<usize>, refresh_context: bool) {
        let (limit, round) = (D::load_timeout(), self.round());
        for &index in &picked {
            self.slots[index].awaiting = false;
        }
        let context = if !refresh_context {
            self.last_context.clone()
        } else {
            None
        };
        let context = match context {
            Some(ctx) => ctx,
            None => {
                match fetch::load_context(&*self.contract, viewer, &self.filters, round).await {
                    Ok(ctx) => {
                        self.last_context = Some(ctx.clone());
                        ctx
                    }
                    Err(failure) => {
                        self.last_context = None;
                        for index in picked {
                            let loaded = match &failure {
                                Some(err) => Loaded::Done(Err(err.clone())),
                                None => Loaded::TimedOut,
                            };
                            self.slots[index].settle(loaded, &self.language, index);
                        }
                        return;
                    }
                }
            }
        };
        // 先收成 Vec 再进 stream：stream 里留着借用参数的闭包时，组件的 future 证明不了 Send。
        let slots = &self.slots;
        let filters = &self.filters;
        let context = &context;
        let loads: Vec<_> = picked
            .into_iter()
            .map(|index| {
                let widget = &*slots[index].widget;
                async move {
                    (
                        index,
                        fetch::fetch(widget, viewer, filters, context, limit, round).await,
                    )
                }
            })
            .collect();
        let outcomes: Vec<_> = stream::iter(loads)
            .buffer_unordered(D::load_concurrency().max(1))
            .collect()
            .await;
        for (index, loaded) in outcomes {
            self.slots[index].settle(loaded, &self.language, index);
        }
    }

    fn all(&self) -> Vec<usize> {
        (0..self.slots.len()).collect()
    }
}

impl<D: DashboardContract> LiveComponent for DashboardPage<D> {
    /// 重挂时浏览器上已有页面，`load_async` 也不在重挂里登记，读数在 mount 里取完再出页。
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.language = ctx.language();
        if ctx.reason() == MountReason::Remount {
            let viewer = ctx.viewer().clone();
            self.load(&viewer, self.all(), true).await;
            return Ok(());
        }
        let widgets = self
            .slots
            .iter_mut()
            .enumerate()
            .map(|(index, slot)| {
                slot.awaiting = true;
                (index, Arc::clone(&slot.widget))
            })
            .collect();
        let (concurrency, limit) = (D::load_concurrency(), D::load_timeout());
        fetch::schedule(
            ctx,
            Arc::clone(&self.contract),
            widgets,
            self.filters.clone(),
            &self.arrivals,
            concurrency,
            limit,
            self.round(),
        );
        Ok(())
    }

    /// 后台取数的结果逐卡写入；不是本页排下的、或已被刷新与重试取代的结果不重渲染。
    async fn info(&mut self, message: &TopicMessage, ctx: &mut EventCtx<'_>) -> LiveResult {
        let arrival = fetch::arrived(message).and_then(|index| {
            let loaded = self
                .arrivals
                .lock()
                .expect("Fly dashboard arrivals")
                .remove(&index)?;
            Some((index, loaded))
        });
        match arrival {
            Some((index, loaded)) if self.slots.get(index).is_some_and(|slot| slot.awaiting) => {
                self.slots[index].awaiting = false;
                self.slots[index].settle(loaded, &self.language, index);
            }
            _ => ctx.skip_render(),
        }
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if let Some(next_filters) = filters::apply_event(&event, ctx, &self.filters) {
            self.filters = next_filters;
            let viewer = ctx.viewer().clone();
            self.load(&viewer, self.all(), true).await;
            return Ok(());
        }
        let (picked, refresh_context) = match event.target.as_str() {
            ACTION_REFRESH => (self.all(), true),
            ACTION_FILTER_RESET => {
                self.filters = self.default_filters.clone();
                (self.all(), true)
            }
            ACTION_RETRY => {
                let index = retry_index(&event)
                    .filter(|index| *index < self.slots.len())
                    .ok_or_else(|| LiveError::invalid("dashboard retry names no widget"))?;
                (vec![index], false)
            }
            target => return Err(LiveError::not_found(format!("unknown event {target}"))),
        };
        let viewer = ctx.viewer().clone();
        self.load(&viewer, picked, refresh_context).await;
        Ok(())
    }

    fn title(&self) -> Option<String> {
        Some(D::localized_label(&self.language))
    }

    fn heading(&self) -> Option<String> {
        Some(D::localized_label(&self.language))
    }

    fn subheading(&self) -> Option<String> {
        D::description(&self.language)
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        let label = D::localized_label(&ctx);
        let mut page = ResourcePage::make(label.clone()).title(label);
        if let Some(description) = D::description(&ctx) {
            page = page.subheading(description);
        }
        if let Some(help) = self.contract.help_action(&ctx) {
            page = page.action(help);
        }
        if let Some(refresh) = D::refresh_label(&ctx) {
            page = page.action(Action::make(ACTION_REFRESH).label(refresh));
        }
        let dashboard = self.slots.iter().fold(
            Dashboard::make(String::new()).page(page.clone()),
            |dashboard, slot| {
                let inner = slot.widget.build(slot.data.as_deref());
                let status = slot.status.clone();
                dashboard.widget(Hosted { inner, status })
            },
        );
        if let Some(schema) = &self.filters_schema {
            let filter_bar = filters::render_bar(schema, &self.filters, &ctx);
            let empty = serde_json::Value::Null;
            let closure = filters::closure_ctx(&ctx, ctx.schema_state().unwrap_or(&empty));
            let body = HtmlDiv::new()
                .class("kxed-dashboard-with-filters")
                .children([filter_bar, dashboard.render_widgets(&closure)])
                .to_html();
            return page.render(&ctx, body);
        }
        LiveComponent::render(&dashboard, ctx)
    }

    fn styles(&self) -> Vec<Style> {
        ResourcePage::styles()
    }
}
