//! widget 容器：把一组卡片铺成响应式栅格。列数由容器宽度决定，
//! 页面不声明断点，卡片只用 `column_span` 表达自己想占几列。

use super::{render_widget, Widget};
use crate::schema::{
    field_api::component_asset_builders, ClosureCtx, ElementKind, SchemaComponent,
};
use crate::{Assets, Html, HtmlDiv, ToHtml};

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

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub fn render_with_context(&self, context: &ClosureCtx<'_>) -> Html {
        HtmlDiv::new()
            .class(ElementKind::WIDGETS.default_classes())
            .children(
                self.widgets
                    .iter()
                    .map(|widget| render_widget(&**widget, context)),
            )
            .to_html()
            .with_assets(&self.assets)
    }
}

impl Default for Widgets {
    fn default() -> Self {
        Self::make()
    }
}

impl SchemaComponent for Widgets {
    fn render_schema(&self, context: &ClosureCtx<'_>) -> Html {
        self.render_with_context(context)
    }
}
