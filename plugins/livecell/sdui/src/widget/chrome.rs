//! 卡片外壳：标题、描述、页脚、列跨度与可见性。widget 自身只产出 body，
//! 外壳统一在这里组装，卡片之间因此不会各写一套 DOM。

use crate::schema::{Closure, ClosureCtx, ElementKind, IntoClosure};
use crate::{Html, HtmlDiv, HtmlH3, HtmlP, HtmlSection, ToHtml};

/// 卡片能跨的最大列数。栅格按可用宽度自适应，跨度只是上限提示，
/// 再大的数只会在窄屏上挤出隐式列。
const MAX_COLUMN_SPAN: u8 = 12;

pub struct WidgetChrome {
    heading: Option<Closure<String>>,
    description: Option<Closure<String>>,
    extra: Option<Closure<Html>>,
    footer: Option<Closure<Html>>,
    column_span: Closure<u8>,
    visible: Closure<bool>,
}

impl WidgetChrome {
    pub fn new() -> Self {
        Self {
            heading: None,
            description: None,
            extra: None,
            footer: None,
            column_span: Closure::value(1),
            visible: Closure::value(true),
        }
    }

    pub fn heading(mut self, heading: impl IntoClosure<String>) -> Self {
        self.heading = Some(heading.into_closure());
        self
    }

    pub fn description(mut self, description: impl IntoClosure<String>) -> Self {
        self.description = Some(description.into_closure());
        self
    }

    /// 标题行右侧的操作区，放「查看详情」这类下钻入口或时间范围切换，由调用方组装。
    pub fn extra(mut self, extra: impl IntoClosure<Html>) -> Self {
        self.extra = Some(extra.into_closure());
        self
    }

    /// 页脚收 `Html`，图例、说明与动作按钮都由调用方自己组装后放进来。
    pub fn footer(mut self, footer: impl IntoClosure<Html>) -> Self {
        self.footer = Some(footer.into_closure());
        self
    }

    pub fn column_span(mut self, span: impl IntoClosure<u8>) -> Self {
        self.column_span = span.into_closure();
        self
    }

    pub fn visible(mut self, visible: impl IntoClosure<bool>) -> Self {
        self.visible = visible.into_closure();
        self
    }

    pub fn is_visible(&self, context: &ClosureCtx<'_>) -> bool {
        self.visible.get(context)
    }

    /// 把 body 装进卡片。跨度写成自定义属性加 `grid-column`：前者是主题改写跨度的钩子，
    /// 后者让默认栅格不需要主题也能跨列，两者都不写断点，列数仍由容器宽度决定。
    pub fn card(&self, context: &ClosureCtx<'_>, body: Html) -> Html {
        let span = self.column_span.get(context).clamp(1, MAX_COLUMN_SPAN);
        let mut card = HtmlSection::new().class(ElementKind::WIDGET.default_classes());
        if span > 1 {
            card = card.attr(
                "style",
                format!("--kxed-widget-span:{span};grid-column:span {span}"),
            );
        }
        if let Some(header) = self.header(context) {
            card = card.child(header);
        }
        card = card.child(
            HtmlDiv::new()
                .class(ElementKind::WIDGET_BODY.default_classes())
                .child(body),
        );
        if let Some(footer) = &self.footer {
            card = card.child(
                HtmlDiv::new()
                    .class(ElementKind::WIDGET_FOOTER.default_classes())
                    .child(footer.get(context)),
            );
        }
        card.to_html()
    }

    fn header(&self, context: &ClosureCtx<'_>) -> Option<Html> {
        let heading = self.heading.as_ref().map(|heading| heading.get(context));
        let description = self
            .description
            .as_ref()
            .map(|description| description.get(context));
        let extra = self.extra.as_ref().map(|extra| extra.get(context));
        if heading.is_none() && description.is_none() && extra.is_none() {
            return None;
        }
        let mut header = HtmlDiv::new().class(ElementKind::WIDGET_HEADER.default_classes());
        if let Some(heading) = heading {
            header = header.child(
                HtmlH3::new()
                    .class(ElementKind::WIDGET_HEADING.default_classes())
                    .child(Html::text(&heading)),
            );
        }
        if let Some(description) = description {
            header = header.child(
                HtmlP::new()
                    .class(ElementKind::WIDGET_DESCRIPTION.default_classes())
                    .child(Html::text(&description)),
            );
        }
        if let Some(extra) = extra {
            header = header.child(HtmlDiv::new().class("kxed-widget-extra").child(extra));
        }
        Some(header.to_html())
    }
}

impl Default for WidgetChrome {
    fn default() -> Self {
        Self::new()
    }
}

/// 为持有 `chrome: WidgetChrome` 的 widget 生成外壳 builder，
/// 自定义 widget 因此拿到与内置 widget 完全一致的链式 API。
#[macro_export]
macro_rules! widget_chrome_builders {
    ($type:ty) => {
        impl $type {
            pub fn heading(mut self, heading: impl $crate::IntoClosure<String>) -> Self {
                self.chrome = std::mem::take(&mut self.chrome).heading(heading);
                self
            }
            pub fn description(mut self, description: impl $crate::IntoClosure<String>) -> Self {
                self.chrome = std::mem::take(&mut self.chrome).description(description);
                self
            }
            pub fn extra(mut self, extra: impl $crate::IntoClosure<$crate::Html>) -> Self {
                self.chrome = std::mem::take(&mut self.chrome).extra(extra);
                self
            }
            pub fn footer(mut self, footer: impl $crate::IntoClosure<$crate::Html>) -> Self {
                self.chrome = std::mem::take(&mut self.chrome).footer(footer);
                self
            }
            pub fn column_span(mut self, span: impl $crate::IntoClosure<u8>) -> Self {
                self.chrome = std::mem::take(&mut self.chrome).column_span(span);
                self
            }
            pub fn visible(mut self, visible: impl $crate::IntoClosure<bool>) -> Self {
                self.chrome = std::mem::take(&mut self.chrome).visible(visible);
                self
            }
        }
    };
}

pub use crate::widget_chrome_builders;
