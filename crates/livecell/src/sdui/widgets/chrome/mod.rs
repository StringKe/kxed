//! 卡片外壳：标题、描述、页脚、列跨度与可见性。widget 自身只产出 body，外壳统一在这里组装，卡片之间因此不会各写一套 DOM。

mod render;

use super::status::{self, WidgetStatus};
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure, SchemaComponent, SchemaNode};
use crate::sdui::{IntoIcon, Lazy, PreEscaped, RenderSink, RenderSsr, ViewState};
use std::sync::Arc;
use std::time::SystemTime;

/// 自带标题带的部件在没有读数时，把状态说明（已渲染的 HTML）装进自己的框。
pub(crate) type Frame = Arc<dyn Fn(&ClosureCtx<'_>, String, &mut RenderSink<'_>) + Send + Sync>;

/// 卡片能跨的最大列数。栅格按可用宽度自适应，跨度只是上限，实际跨度由 CSS 按当前列数封顶。
const MAX_COLUMN_SPAN: u8 = 12;

#[derive(Clone)]
pub struct WidgetChrome {
    id: Option<String>,
    kind: Option<&'static str>,
    heading: Option<Closure<String>>,
    icon: Option<PreEscaped<String>>,
    default_icon: Option<crate::sdui::Icon>,
    description: Option<Closure<String>>,
    extra: Option<SchemaNode>,
    footer: Option<SchemaNode>,
    column_span: Closure<u8>,
    visible: Closure<bool>,
    state: Closure<ViewState>,
    updated_at: Option<Closure<SystemTime>>,
    stale: Closure<bool>,
    push_transport: Option<crate::PushTransport>,
    bare: bool,
    frame: Option<Frame>,
}

impl WidgetChrome {
    pub fn new() -> Self {
        Self {
            id: None,
            kind: None,
            heading: None,
            icon: None,
            default_icon: None,
            description: None,
            extra: None,
            footer: None,
            column_span: Closure::value(1),
            visible: Closure::value(true),
            state: Closure::value(ViewState::Ready),
            updated_at: None,
            stale: Closure::value(false),
            push_transport: None,
            bare: false,
            frame: None,
        }
    }

    /// body 自己画标题与外框的部件用它：外壳只占栅格位置，body 不出现的状态下由 `frame` 画同一个框。
    pub(crate) fn self_framed(frame: Frame) -> Self {
        Self {
            frame: Some(frame),
            ..Self::new()
        }
    }

    value_builders! {
        push_transport(transport: crate::PushTransport) => push_transport = Some(transport);
        widget_id(id: impl Into<String>) => id = Some(id.into());
        widget_kind(kind: &'static str) => kind = Some(kind);
    }

    closure_builders! {
        /// 这一块卡片的数据状态。非 `Ready` 时标题与页脚照常显示，body 换成一句状态说明，卡片带 `data-state`，加载中另带 `aria-busy`；同一仪表盘里其他卡片不受影响。
        state(state: ViewState);
        /// 读数的取数时刻，标题行右侧显示「更新于」加一个 `<time>`：服务端写到分钟的 UTC 文本，browser runtime 按查看者的时区改写，与 `DateColumn::viewer_time_zone` 同一机制。
        updated_at(time: SystemTime) => Some;
        /// 标记读数已过期（例如数据源超时、显示的是上一次的结果）：卡片带 `data-kxed-stale`，更新时间显示数据可能已过期。
        stale(stale: bool);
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

    /// 标题文字前的图标；没有标题时不显示。
    pub fn icon(mut self, icon: impl IntoIcon) -> Self {
        self.icon = Some(icon.into_icon());
        self
    }

    /// 调用方没写 `icon` 时用它；部件排在带图标的分节里时不画。
    pub(crate) fn default_icon(mut self, icon: crate::sdui::Icon) -> Self {
        self.default_icon = Some(icon);
        self
    }

    #[cfg(feature = "fly")]
    pub(crate) fn heading_text(&self, ctx: &ClosureCtx<'_>) -> Option<String> {
        self.heading.as_ref().map(|heading| heading.get(ctx))
    }

    pub fn description(mut self, description: impl IntoClosure<String>) -> Self {
        self.description = Some(description.into_closure());
        self
    }

    /// 标题行右侧的操作区，放「查看详情」这类下钻入口或时间范围切换，由调用方组装。
    pub fn extra(mut self, extra: impl SchemaComponent) -> Self {
        self.extra = Some(SchemaNode::component(extra));
        self
    }

    /// 页脚收 `impl SchemaComponent`，图例、说明与动作按钮都由调用方自己组装后放进来。
    pub fn footer(mut self, footer: impl SchemaComponent) -> Self {
        self.footer = Some(SchemaNode::component(footer));
        self
    }

    pub fn column_span(mut self, span: impl IntoClosure<u8>) -> Self {
        self.column_span = span.into_closure();
        self
    }

    /// 让卡片占据整行（上限为 `MAX_COLUMN_SPAN`，实际跨度由 CSS 按容器当前列数封顶）。
    pub fn column_span_full(self) -> Self {
        self.column_span(MAX_COLUMN_SPAN)
    }

    pub fn visible(mut self, visible: impl IntoClosure<bool>) -> Self {
        self.visible = visible.into_closure();
        self
    }

    pub fn hidden(self) -> Self {
        self.hidden_if(true)
    }

    /// 不画卡片边框、背景与内边距：标题与描述成为 body 上方的普通区块标题，不加分隔线，适合本身带边框的表格贴地放。
    pub fn bare(mut self) -> Self {
        self.bare = true;
        self
    }

    pub fn hidden_if(mut self, hidden: impl IntoClosure<bool>) -> Self {
        let hidden = hidden.into_closure();
        self.visible = Closure::new(move |ctx| !hidden.get(ctx));
        self
    }

    pub fn is_visible(&self, ctx: &ClosureCtx<'_>) -> bool {
        self.visible.get(ctx)
    }

    /// 把 body 装进卡片。跨度只写成 `--kxed-widget-span`，`widget.css` 按容器当前列数封顶后才落到 `grid-column`，窄屏单列时跨度收回 1；非 `Ready` 时忽略传入的 body，渲染状态说明。
    pub fn card(&self, ctx: &ClosureCtx<'_>, body: impl RenderSsr, sink: &mut RenderSink<'_>) {
        self.card_with(ctx, body, self.status(ctx), sink);
    }

    /// 同 `card`，状态取传入的 `status`，不读外壳自己声明的 `state`、`updated_at` 与 `stale`。
    pub fn card_with(
        &self,
        ctx: &ClosureCtx<'_>,
        body: impl RenderSsr,
        shown: WidgetStatus,
        sink: &mut RenderSink<'_>,
    ) {
        match shown.state {
            ViewState::Ready => self.assemble(ctx, body, shown, sink),
            _ => {
                let status_copy = shown.clone();
                self.assemble(
                    ctx,
                    Lazy(|s: &mut crate::RenderSink<'_>| status::body(&status_copy, ctx, s)),
                    shown,
                    sink,
                );
            }
        }
    }

    /// 加载中的卡片用 widget 自己给的同形占位作 body，读数到达时版式不跳。
    pub(super) fn card_loading(
        &self,
        ctx: &ClosureCtx<'_>,
        skeleton: impl RenderSsr,
        shown: WidgetStatus,
        sink: &mut RenderSink<'_>,
    ) {
        self.assemble(ctx, skeleton, shown, sink);
    }
}

impl Default for WidgetChrome {
    fn default() -> Self {
        Self::new()
    }
}

/// 为持有 `chrome: WidgetChrome` 的 widget 生成外壳 builder，自定义 widget 因此拿到与内置 widget 完全一致的链式 API。
#[macro_export]
macro_rules! widget_chrome_builders {
    ($type:ty) => {
        impl $type {
            pub fn widget_id(mut self, id: impl Into<String>) -> Self {
                self.chrome = std::mem::take(&mut self.chrome).widget_id(id);
                self
            }
            pub fn heading(mut self, heading: impl $crate::sdui::IntoClosure<String>) -> Self {
                self.chrome = std::mem::take(&mut self.chrome).heading(heading);
                self
            }
            pub fn icon(mut self, icon: impl $crate::sdui::IntoIcon) -> Self {
                self.chrome = std::mem::take(&mut self.chrome).icon(icon);
                self
            }
            pub fn description(
                mut self,
                description: impl $crate::sdui::IntoClosure<String>,
            ) -> Self {
                self.chrome = std::mem::take(&mut self.chrome).description(description);
                self
            }
            pub fn extra(mut self, extra: impl $crate::sdui::SchemaComponent) -> Self {
                self.chrome = std::mem::take(&mut self.chrome).extra(extra);
                self
            }
            pub fn footer(mut self, footer: impl $crate::sdui::SchemaComponent) -> Self {
                self.chrome = std::mem::take(&mut self.chrome).footer(footer);
                self
            }
            pub fn column_span(mut self, span: impl $crate::sdui::IntoClosure<u8>) -> Self {
                self.chrome = std::mem::take(&mut self.chrome).column_span(span);
                self
            }
            pub fn column_span_full(mut self) -> Self {
                self.chrome = std::mem::take(&mut self.chrome).column_span_full();
                self
            }
            pub fn visible(mut self, visible: impl $crate::sdui::IntoClosure<bool>) -> Self {
                self.chrome = std::mem::take(&mut self.chrome).visible(visible);
                self
            }
            pub fn hidden(self) -> Self {
                self.hidden_if(true)
            }
            pub fn bare(mut self) -> Self {
                self.chrome = std::mem::take(&mut self.chrome).bare();
                self
            }
            pub fn hidden_if(mut self, hidden: impl $crate::sdui::IntoClosure<bool>) -> Self {
                self.chrome = std::mem::take(&mut self.chrome).hidden_if(hidden);
                self
            }
            pub fn state(
                mut self,
                state: impl $crate::sdui::IntoClosure<$crate::sdui::ViewState>,
            ) -> Self {
                self.chrome = std::mem::take(&mut self.chrome).state(state);
                self
            }
            pub fn updated_at(
                mut self,
                time: impl $crate::sdui::IntoClosure<::std::time::SystemTime>,
            ) -> Self {
                self.chrome = std::mem::take(&mut self.chrome).updated_at(time);
                self
            }
            pub fn stale(mut self, stale: impl $crate::sdui::IntoClosure<bool>) -> Self {
                self.chrome = std::mem::take(&mut self.chrome).stale(stale);
                self
            }
            pub fn push_transport(mut self, transport: $crate::PushTransport) -> Self {
                self.chrome = std::mem::take(&mut self.chrome).push_transport(transport);
                self
            }
        }
    };
}

pub use crate::sdui::widget_chrome_builders;
