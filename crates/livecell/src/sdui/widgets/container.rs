//! widget 容器：把一组卡片铺成响应式栅格。列数由容器宽度决定，页面不声明断点，卡片只用 `column_span` 表达自己想占几列。

use super::{render_widget, Widget};
use crate::sdui::schema::{field_api::component_asset_builders, ClosureCtx, ElementKind};
use crate::sdui::{push_assets, Assets, RenderSink};

pub struct Widgets {
    widgets: Vec<Box<dyn Widget>>,
    assets: Assets,
}

impl Widgets {
    pub fn make() -> Self {
        Self {
            widgets: Vec::new(),
            assets: Assets::default(),
        }
    }

    component_asset_builders!(assets);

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
