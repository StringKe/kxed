//! 仪表盘页面骨架：header、body、footer 三段 widget 栅格。widget 自己不取数，数据在装载时给定；需要异步取数的仪表盘把它放进自己的组件，在 mount 里取好后 `set_data`，取数的结论用 `set_state(ViewState)` 交代，加载、无数据、读取失败与无权不会被画成一排 0。

use super::ResourcePage;
use crate::hooks::{DashboardHook, HookPayload};
use crate::sdui::schema::{ClosureCtx, ElementKind, SchemaComponent};
use crate::sdui::widgets::{render_widget, Widget};
use crate::sdui::{
    view, Lazy, LiveComponent, RenderCtx, RenderSink, RenderSsr, StatusView, Style, ViewState,
};
use serde_json::Value;

struct Slot {
    sort: i32,
    widget: Box<dyn Widget>,
}

/// 栅格列数。只写变量不写 class，断点由 `layout.css` 的 `--kxed-cols*` 链决定。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Columns {
    base: Option<u16>,
    small: Option<u16>,
    medium: Option<u16>,
    large: Option<u16>,
}

impl Columns {
    fn style(self) -> Option<String> {
        let declarations: Vec<String> = [
            ("--kxed-cols", self.base),
            ("--kxed-cols-sm", self.small),
            ("--kxed-cols-md", self.medium),
            ("--kxed-cols-lg", self.large),
        ]
        .into_iter()
        .filter_map(|(name, value)| value.map(|value| format!("{name}:{}", value.max(1))))
        .collect();
        (!declarations.is_empty()).then(|| declarations.join(";"))
    }
}

pub struct Dashboard {
    id: Option<String>,
    page: ResourcePage,
    header: Vec<Slot>,
    body: Vec<Slot>,
    footer: Vec<Slot>,
    columns: Columns,
    data: Value,
    state: ViewState,
    status_view: Option<StatusViewHook>,
    push_transport: Option<crate::PushTransport>,
}

type StatusViewHook = Box<dyn Fn(StatusView) -> StatusView + Send + Sync>;

impl Dashboard {
    pub fn make(heading: impl Into<String>) -> Self {
        let heading = heading.into();
        Self {
            id: None,
            page: ResourcePage::make(heading.clone()).title(heading),
            header: Vec::new(),
            body: Vec::new(),
            footer: Vec::new(),
            columns: Columns::default(),
            data: Value::Null,
            state: ViewState::Ready,
            status_view: None,
            push_transport: None,
        }
    }

    pub fn push_transport(mut self, transport: crate::PushTransport) -> Self {
        self.push_transport = Some(transport);
        self
    }

    pub fn id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// 栅格区此刻的状态，缺省 `Ready`。其余状态按 `StatusView` 的呈现换掉三段栅格，页头保留。
    pub fn state(mut self, state: ViewState) -> Self {
        self.state = state;
        self
    }

    pub fn set_state(&mut self, state: ViewState) {
        self.state = state;
    }

    pub fn view_state(&self) -> &ViewState {
        &self.state
    }

    /// 定制非 `Ready` 状态的呈现：空态入口、重试按钮、无权与不存在页都用 `StatusView` 自己的 builder 写，例如 `status_view(|view| view.empty(..).retry("reloadOverview"))`。
    pub fn status_view(
        mut self,
        configure: impl Fn(StatusView) -> StatusView + Send + Sync + 'static,
    ) -> Self {
        self.status_view = Some(Box::new(configure));
        self
    }

    pub fn page(mut self, page: ResourcePage) -> Self {
        self.page = page;
        self
    }

    pub fn subheading(mut self, subheading: impl Into<String>) -> Self {
        self.page = self.page.subheading(subheading);
        self
    }

    pub fn columns(mut self, columns: u16) -> Self {
        self.columns.base = Some(columns);
        self
    }

    pub fn columns_sm(mut self, columns: u16) -> Self {
        self.columns.small = Some(columns);
        self
    }

    pub fn columns_md(mut self, columns: u16) -> Self {
        self.columns.medium = Some(columns);
        self
    }

    pub fn columns_lg(mut self, columns: u16) -> Self {
        self.columns.large = Some(columns);
        self
    }

    /// 正文 widget，排序值默认 0。同一排序值按加入顺序排列。
    pub fn widget(self, widget: impl Widget) -> Self {
        self.widget_sorted(0, widget)
    }

    pub fn widget_sorted(mut self, sort: i32, widget: impl Widget) -> Self {
        self.body.push(Slot {
            sort,
            widget: Box::new(widget),
        });
        self
    }

    pub fn header_widget(self, widget: impl Widget) -> Self {
        self.header_widget_sorted(0, widget)
    }

    pub fn header_widget_sorted(mut self, sort: i32, widget: impl Widget) -> Self {
        self.header.push(Slot {
            sort,
            widget: Box::new(widget),
        });
        self
    }

    pub fn footer_widget(self, widget: impl Widget) -> Self {
        self.footer_widget_sorted(0, widget)
    }

    pub fn footer_widget_sorted(mut self, sort: i32, widget: impl Widget) -> Self {
        self.footer.push(Slot {
            sort,
            widget: Box::new(widget),
        });
        self
    }

    /// widget 闭包的求值根。取数在页面的 mount 或 event 里完成，render 保持同步。
    pub fn data(mut self, data: Value) -> Self {
        self.data = data;
        self
    }

    pub fn set_data(&mut self, data: Value) {
        self.data = data;
    }

    pub fn document_title(&self) -> Option<&str> {
        self.page.document_title()
    }

    /// 三段栅格，不含页头。把仪表盘嵌进别的页面时用它；非 `Ready` 时是对应的状态呈现。
    pub fn render_widgets(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        if self.state != ViewState::Ready {
            let mut view = StatusView::make(self.state.clone());
            if let Some(configure) = &self.status_view {
                view = configure(view);
            }
            view.render_schema(ctx, sink);
            return;
        }
        let render_ctx = ctx.render_ctx();
        let payload = HookPayload::Dashboard {
            id: self.id.as_deref().or_else(|| {
                render_ctx
                    .map(|rc| rc.component_id())
                    .filter(|id| !id.is_empty())
            }),
        };
        let dashboard_class = ElementKind::RESOURCE_DASHBOARD.default_classes();
        view! {
            <div class={dashboard_class}>
                {Lazy::new(|s| {
                    if let Some(rc) = render_ctx {
                        rc.render_hook_to(DashboardHook::HeaderWidgetsBefore, payload, s);
                    }
                    self.render_section(ElementKind::RESOURCE_DASHBOARD_HEADER, &self.header, ctx, s);
                    if let Some(rc) = render_ctx {
                        rc.render_hook_to(DashboardHook::HeaderWidgetsAfter, payload, s);
                    }
                    self.render_section(ElementKind::RESOURCE_DASHBOARD_BODY, &self.body, ctx, s);
                    if let Some(rc) = render_ctx {
                        rc.render_hook_to(DashboardHook::FooterWidgetsBefore, payload, s);
                    }
                    self.render_section(ElementKind::RESOURCE_DASHBOARD_FOOTER, &self.footer, ctx, s);
                    if let Some(rc) = render_ctx {
                        rc.render_hook_to(DashboardHook::FooterWidgetsAfter, payload, s);
                    }
                })}
            </div>
        }
        .render_to(sink);
    }

    fn render_section(
        &self,
        kind: ElementKind,
        slots: &[Slot],
        ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        if slots.is_empty() {
            return;
        }
        let mut ordered: Vec<&Slot> = slots.iter().collect();
        ordered.sort_by_key(|slot| slot.sort);
        let style = self.columns.style();
        let class = match &style {
            Some(_) => format!(
                "{} {}",
                ElementKind::GRID.default_classes(),
                kind.default_classes()
            ),
            None => format!(
                "{} {}",
                ElementKind::WIDGETS.default_classes(),
                kind.default_classes()
            ),
        };
        let ordered_ref = &ordered;
        view! {
            <div class={&class} style={style.as_deref()}>
                {Lazy::new(|s| {
                    for slot in ordered_ref {
                        render_widget(slot.widget.as_ref(), ctx, s);
                    }
                })}
            </div>
        }
        .render_to(sink);
    }
}

impl RenderSsr for Dashboard {
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        self.render_widgets(&ClosureCtx::empty(), sink);
    }
}

impl SchemaComponent for Dashboard {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        self.render_widgets(ctx, sink);
    }
}

impl LiveComponent for Dashboard {
    /// 文案与页头读同一份 `ResourcePage`，因此首屏 `<title>` 与 `<h1>` 不会各说各话。
    fn title(&self) -> Option<String> {
        self.page.document_title().map(str::to_string)
    }

    fn heading(&self) -> Option<String> {
        Some(self.page.current_heading().to_string())
    }

    fn subheading(&self) -> Option<String> {
        self.page.current_subheading().map(str::to_string)
    }

    fn push_transport(&self) -> Option<crate::PushTransport> {
        self.push_transport
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl RenderSsr {
        let inner = ResourcePage::inner_ctx(&ctx);
        Lazy::new(move |sink| {
            let cctx = super::closure_ctx(&ctx).with_render_ctx(&ctx);
            let widgets = Lazy::new(|s| self.render_widgets(&cctx, s));
            self.page.shell(&inner, true, widgets, sink);
        })
    }

    fn schema_state(&self) -> Value {
        self.data.clone()
    }

    fn styles(&self) -> Vec<Style> {
        ResourcePage::styles()
    }
}
