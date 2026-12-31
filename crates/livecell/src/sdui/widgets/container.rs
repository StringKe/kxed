//! widget 容器：把一组卡片铺成响应式栅格。列数由容器宽度决定，页面不声明断点，卡片只用 `column_span` 表达自己想占几列。

use super::{Widget, render_widget};
use crate::sdui::schema::{ClosureCtx, ElementKind, field_api::component_asset_builders};
use crate::sdui::{Assets, RenderSink, push_assets};

pub struct Widgets {
    widgets: Vec<Box<dyn Widget>>,
    assets: Assets,
    // 读这两项的只有 Fly 的列表页。
    #[cfg_attr(not(feature = "fly"), allow(dead_code))]
    page_help: Option<String>,
    #[cfg_attr(not(feature = "fly"), allow(dead_code))]
    page_subheading: Option<String>,
}

impl Widgets {
    pub fn make() -> Self {
        Self {
            widgets: Vec::new(),
            assets: Assets::default(),
            page_help: None,
            page_subheading: None,
        }
    }

    component_asset_builders!(assets);

    /// 页头标题旁问号里的说明，随这次取数结果更新。只有 `ListPage::header_widgets` 读它，空串按没有处理。
    pub fn page_help(mut self, text: impl Into<String>) -> Self {
        self.page_help = Some(text.into()).filter(|text| !text.is_empty());
        self
    }

    /// 页头标题下的一行小字，盖过 `ListPage::subheading`。读取方与空串处理同 [`Self::page_help`]。
    pub fn page_subheading(mut self, text: impl Into<String>) -> Self {
        self.page_subheading = Some(text.into()).filter(|text| !text.is_empty());
        self
    }

    #[cfg(feature = "fly")]
    pub(crate) fn current_page_help(&self) -> Option<&str> {
        self.page_help.as_deref()
    }

    #[cfg(feature = "fly")]
    pub(crate) fn current_page_subheading(&self) -> Option<&str> {
        self.page_subheading.as_deref()
    }

    pub fn widget(mut self, widget: impl Widget) -> Self {
        self.widgets.push(Box::new(widget));
        self
    }

    /// 收已经装箱的 widget，混排不同类型时用它。
    pub fn boxed(mut self, widget: Box<dyn Widget>) -> Self {
        self.widgets.push(widget);
        self
    }

    pub fn widgets<W>(mut self, widgets: impl IntoIterator<Item = W>) -> Self
    where
        W: Widget,
    {
        self.widgets.extend(
            widgets
                .into_iter()
                .map(|widget| Box::new(widget) as Box<dyn Widget>),
        );
        self
    }

    pub fn len(&self) -> usize {
        self.widgets.len()
    }

    pub fn is_empty(&self) -> bool {
        self.widgets.is_empty()
    }

    pub fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let class = ElementKind::WIDGETS.default_classes();
        let body = crate::Lazy::new(|s: &mut RenderSink<'_>| {
            for widget in &self.widgets {
                render_widget(&**widget, ctx, s);
            }
        });
        sink.render(crate::view! {
            <div class={class}>{&body}</div>
        });
        push_assets(sink, &self.assets);
    }
}

impl Default for Widgets {
    fn default() -> Self {
        Self::make()
    }
}

crate::sdui::schema::impl_schema_render!(Widgets);
