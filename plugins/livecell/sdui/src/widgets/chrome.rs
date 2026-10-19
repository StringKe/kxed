//! 卡片外壳：标题、描述、页脚、列跨度与可见性。widget 自身只产出 body，
//! 外壳统一在这里组装，卡片之间因此不会各写一套 DOM。

use super::status::{self, WidgetStatus};
use crate::schema::{Closure, ClosureCtx, ElementKind, IntoClosure};
use crate::{Html, HtmlDiv, HtmlH3, HtmlP, HtmlSection, ToHtml, ViewState};
use std::time::SystemTime;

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
    state: Closure<ViewState>,
    updated_at: Option<Closure<SystemTime>>,
    stale: Closure<bool>,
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
            state: Closure::value(ViewState::Ready),
            updated_at: None,
            stale: Closure::value(false),
        }
    }

    /// 这一块卡片的数据状态。非 `Ready` 时标题与页脚照常显示，body 换成一句状态说明，
    /// 卡片带 `data-state`，加载中另带 `aria-busy`；同一仪表盘里其他卡片不受影响。
    pub fn state(mut self, state: impl IntoClosure<ViewState>) -> Self {
        self.state = state.into_closure();
        self
    }

    /// 读数的取数时刻，页脚显示「更新于」加一个 `<time>`：服务端写到分钟的 UTC 文本，
    /// browser runtime 按查看者的时区改写，与 `DateColumn::viewer_time_zone` 同一机制。
    pub fn updated_at(mut self, time: impl IntoClosure<SystemTime>) -> Self {
        self.updated_at = Some(time.into_closure());
        self
    }

    /// 标记读数已过期（例如数据源超时、显示的是上一次的结果）：卡片带 `data-kxed-stale`，页脚改说数据可能已过期。
    pub fn stale(mut self, stale: impl IntoClosure<bool>) -> Self {
        self.stale = stale.into_closure();
        self
    }

    pub fn is_ready(&self, ctx: &ClosureCtx<'_>) -> bool {
        self.state.get(ctx) == ViewState::Ready
    }

    /// 外壳自己声明的 `state`、`updated_at` 与 `stale` 的求值结果。
    pub fn status(&self, ctx: &ClosureCtx<'_>) -> WidgetStatus {
        WidgetStatus {
            state: self.state.get(ctx),
            updated_at: self.updated_at.as_ref().map(|time| time.get(ctx)),
            stale: self.stale.get(ctx),
            retry: None,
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

    pub fn hidden(self) -> Self {
        self.hidden_if(true)
    }

    pub fn hidden_if(mut self, hidden: impl IntoClosure<bool>) -> Self {
        let hidden = hidden.into_closure();
        self.visible = Closure::new(move |ctx| !hidden.get(ctx));
        self
    }

    pub fn is_visible(&self, ctx: &ClosureCtx<'_>) -> bool {
        self.visible.get(ctx)
    }

    /// 把 body 装进卡片。跨度写成自定义属性加 `grid-column`：前者是主题改写跨度的钩子，
    /// 后者让默认栅格不需要主题也能跨列，两者都不写断点，列数仍由容器宽度决定。
    /// 非 `Ready` 时忽略传入的 body，改写状态说明。
    pub fn card(&self, ctx: &ClosureCtx<'_>, body: Html) -> Html {
        self.card_with(ctx, body, self.status(ctx))
    }

    /// 同 `card`，状态取传入的 `status`，不读外壳自己声明的 `state`、`updated_at` 与 `stale`。
    pub fn card_with(&self, ctx: &ClosureCtx<'_>, body: Html, shown: WidgetStatus) -> Html {
        let span = self.column_span.get(ctx).clamp(1, MAX_COLUMN_SPAN);
        let body = match shown.state {
            ViewState::Ready => body,
            _ => status::body(&shown, ctx),
        };
        let WidgetStatus {
            state,
            updated_at: updated,
            stale,
            ..
        } = shown;
        let mut card = HtmlSection::new().class(ElementKind::WIDGET.default_classes());
        if span > 1 {
            card = card.attr(
                "style",
                format!("--kxed-widget-span:{span};grid-column:span {span}"),
            );
        }
        if let Some(name) = status::state_name(&state) {
            card = card.data("state", name);
        }
        if state == ViewState::Loading {
            card = card.aria("busy", "true");
        }
        if stale {
            card = card.data("kxed-stale", "true");
        }
        if let Some(header) = self.header(ctx) {
            card = card.child(header);
        }
        card = card.child(
            HtmlDiv::new()
                .class(ElementKind::WIDGET_BODY.default_classes())
                .child(body),
        );
        let note = status::freshness(ctx, updated, stale);
        if self.footer.is_some() || note.is_some() {
            let mut footer = HtmlDiv::new().class(ElementKind::WIDGET_FOOTER.default_classes());
            if let Some(content) = &self.footer {
                footer = footer.child(content.get(ctx));
            }
            if let Some(note) = note {
                footer = footer.child(note);
            }
            card = card.child(footer);
        }
        card.to_html()
    }

    fn header(&self, ctx: &ClosureCtx<'_>) -> Option<Html> {
        let heading = self.heading.as_ref().map(|heading| heading.get(ctx));
        let description = self
            .description
            .as_ref()
            .map(|description| description.get(ctx));
        let extra = self.extra.as_ref().map(|extra| extra.get(ctx));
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
            pub fn hidden(self) -> Self {
                self.hidden_if(true)
            }
            pub fn hidden_if(mut self, hidden: impl $crate::IntoClosure<bool>) -> Self {
                self.chrome = std::mem::take(&mut self.chrome).hidden_if(hidden);
                self
            }
            pub fn state(mut self, state: impl $crate::IntoClosure<$crate::ViewState>) -> Self {
                self.chrome = std::mem::take(&mut self.chrome).state(state);
                self
            }
            pub fn updated_at(
                mut self,
                time: impl $crate::IntoClosure<::std::time::SystemTime>,
            ) -> Self {
                self.chrome = std::mem::take(&mut self.chrome).updated_at(time);
                self
            }
            pub fn stale(mut self, stale: impl $crate::IntoClosure<bool>) -> Self {
                self.chrome = std::mem::take(&mut self.chrome).stale(stale);
                self
            }
        }
    };
}

pub use crate::widget_chrome_builders;
