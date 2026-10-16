//! 仪表盘页面骨架：header、body、footer 三段 widget 栅格。widget 自己不取数，
//! 数据在装载时给定；需要异步取数的仪表盘把它放进自己的组件，在 mount 里取好后 `set_state`，
//! 取数的结论用 `set_status` 交代，加载、无数据、读取失败与无权不会被画成一排 0。

use super::ResourcePage;
use crate::schema::{ClosureCtx, ElementKind, SchemaComponent, SchemaNode};
use crate::widgets::{render_widget, Widget};
use crate::{Html, HtmlDiv, LiveComponent, RenderCtx, StatusView, Style, ToHtml, ViewState};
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
    page: ResourcePage,
    header: Vec<Slot>,
    body: Vec<Slot>,
    footer: Vec<Slot>,
    columns: Columns,
    state: Value,
    status: ViewState,
    empty: Option<SchemaNode>,
    retry: Option<String>,
}

impl Dashboard {
    pub fn new(heading: impl Into<String>) -> Self {
        let heading = heading.into();
        Self {
            page: ResourcePage::new(heading.clone()).title(heading),
            header: Vec::new(),
            body: Vec::new(),
            footer: Vec::new(),
            columns: Columns::default(),
            state: Value::Null,
            status: ViewState::Ready,
            empty: None,
            retry: None,
        }
    }

    /// 栅格区此刻的状态，缺省 `Ready`。其余状态按 `StatusView` 的默认呈现换掉三段栅格，页头保留。
    pub fn status(mut self, status: ViewState) -> Self {
        self.status = status;
        self
    }

    pub fn set_status(&mut self, status: ViewState) {
        self.status = status;
    }

    pub fn current_status(&self) -> &ViewState {
        &self.status
    }

    /// `Empty` 时的呈现，例如介绍工作台用途并给出开始工作的入口。
    pub fn empty(mut self, empty: impl SchemaComponent) -> Self {
        self.empty = Some(SchemaNode::component(empty));
        self
    }

    /// 读取失败时结果页里的重试按钮，点击发出 `action`，由页面在 event 里重新取数。
    pub fn retry(mut self, action: impl Into<String>) -> Self {
        self.retry = Some(action.into());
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
    pub fn state(mut self, state: Value) -> Self {
        self.state = state;
        self
    }

    pub fn set_state(&mut self, state: Value) {
        self.state = state;
    }

    pub fn document_title(&self) -> Option<&str> {
        self.page.document_title()
    }

    /// 三段栅格，不含页头。把仪表盘嵌进别的页面时用它；非 `Ready` 时是对应的状态呈现。
    pub fn render_widgets(&self, ctx: &ClosureCtx<'_>) -> Html {
        if self.status != ViewState::Ready {
            let mut status = StatusView::make(self.status.clone());
            if let Some(empty) = &self.empty {
                status = status.empty(empty.clone());
            }
            if let Some(action) = &self.retry {
                status = status.retry(action.clone());
            }
            return status.render_schema(ctx);
        }
        HtmlDiv::new()
            .class(ElementKind::RESOURCE_DASHBOARD.default_classes())
            .child(self.section(ElementKind::RESOURCE_DASHBOARD_HEADER, &self.header, ctx))
            .child(self.section(ElementKind::RESOURCE_DASHBOARD_BODY, &self.body, ctx))
            .child(self.section(ElementKind::RESOURCE_DASHBOARD_FOOTER, &self.footer, ctx))
            .to_html()
    }

    fn section(&self, kind: ElementKind, slots: &[Slot], ctx: &ClosureCtx<'_>) -> Html {
        if slots.is_empty() {
            return Html::default();
        }
        let mut ordered: Vec<&Slot> = slots.iter().collect();
        ordered.sort_by_key(|slot| slot.sort);
        let mut section = HtmlDiv::new()
            .class(ElementKind::GRID.default_classes())
            .class(kind.default_classes());
        if let Some(style) = self.columns.style() {
            section = section.attr("style", style);
        }
        section
            .children(
                ordered
                    .into_iter()
                    .map(|slot| render_widget(slot.widget.as_ref(), ctx)),
            )
            .to_html()
    }
}

impl SchemaComponent for Dashboard {
    fn render_schema(&self, ctx: &ClosureCtx<'_>) -> Html {
        self.render_widgets(ctx)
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

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        let body = self.render_widgets(&super::closure_ctx(&ctx));
        self.page.render(&ctx, body)
    }

    fn schema_state(&self) -> Value {
        self.state.clone()
    }

    fn styles(&self) -> Vec<Style> {
        ResourcePage::styles()
    }
}
