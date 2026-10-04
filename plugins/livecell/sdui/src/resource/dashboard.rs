//! 仪表盘页面骨架：header、body、footer 三段 widget 栅格。widget 自己不取数，
//! 数据在装载时给定；需要异步取数的仪表盘把它放进自己的组件，在 mount 里取好后 `set_state`。

use super::ResourcePage;
use crate::schema::{ClosureCtx, ElementKind, SchemaComponent};
use crate::widget::{render_widget, Widget};
use crate::{
    ComponentEvent, ComponentFuture, EventContext, Html, HtmlDiv, LiveComponent, LiveError,
    RenderContext, Style, ToHtml,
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
    page: ResourcePage,
    header: Vec<Slot>,
    body: Vec<Slot>,
    footer: Vec<Slot>,
    columns: Columns,
    state: Value,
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
        }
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

    /// 三段栅格，不含页头。把仪表盘嵌进别的页面时用它。
    pub fn render_widgets(&self, context: &ClosureCtx<'_>) -> Html {
        HtmlDiv::new()
            .class(ElementKind::RESOURCE_DASHBOARD.default_classes())
            .child(self.section(
                ElementKind::RESOURCE_DASHBOARD_HEADER,
                &self.header,
                context,
            ))
            .child(self.section(ElementKind::RESOURCE_DASHBOARD_BODY, &self.body, context))
            .child(self.section(
                ElementKind::RESOURCE_DASHBOARD_FOOTER,
                &self.footer,
                context,
            ))
            .to_html()
    }

    fn section(&self, kind: ElementKind, slots: &[Slot], context: &ClosureCtx<'_>) -> Html {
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
                    .map(|slot| render_widget(slot.widget.as_ref(), context)),
            )
            .to_html()
    }
}

impl SchemaComponent for Dashboard {
    fn render_schema(&self, context: &ClosureCtx<'_>) -> Html {
        self.render_widgets(context)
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

    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move {
            Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            )))
        })
    }

    fn render(&self, context: RenderContext<'_>) -> Html {
        let body = self.render_widgets(&super::closure_ctx(&context));
        self.page.render(&context, body)
    }

    fn schema_state(&self) -> Value {
        self.state.clone()
    }

    fn styles(&self) -> Vec<Style> {
        ResourcePage::styles()
    }
}
