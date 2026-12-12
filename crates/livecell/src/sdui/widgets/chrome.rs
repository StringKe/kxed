//! 卡片外壳：标题、描述、页脚、列跨度与可见性。widget 自身只产出 body，外壳统一在这里组装，卡片之间因此不会各写一套 DOM。

use super::status::{self, WidgetStatus};
use crate::hooks::{DashboardHook, HookPayload};
use crate::sdui::schema::{
    Closure, ClosureCtx, ElementKind, IntoClosure, SchemaComponent, SchemaNode,
};
use crate::sdui::{push_style, Lazy, RenderSink, RenderSsr, ViewState};
use std::time::SystemTime;

/// 卡片能跨的最大列数。栅格按可用宽度自适应，跨度只是上限，实际跨度由 CSS 按当前列数封顶。
const MAX_COLUMN_SPAN: u8 = 12;

pub struct WidgetChrome {
    id: Option<String>,
    kind: Option<&'static str>,
    heading: Option<Closure<String>>,
    description: Option<Closure<String>>,
    extra: Option<SchemaNode>,
    footer: Option<SchemaNode>,
    column_span: Closure<u8>,
    visible: Closure<bool>,
    state: Closure<ViewState>,
    updated_at: Option<Closure<SystemTime>>,
    stale: Closure<bool>,
    push_transport: Option<crate::PushTransport>,
}

impl WidgetChrome {
    pub fn new() -> Self {
        Self {
            id: None,
            kind: None,
            heading: None,
            description: None,
            extra: None,
            footer: None,
            column_span: Closure::value(1),
            visible: Closure::value(true),
            state: Closure::value(ViewState::Ready),
            updated_at: None,
            stale: Closure::value(false),
            push_transport: None,
        }
    }

    pub fn push_transport(mut self, transport: crate::PushTransport) -> Self {
        self.push_transport = Some(transport);
        self
    }

    pub fn widget_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn widget_kind(mut self, kind: &'static str) -> Self {
        self.kind = Some(kind);
        self
    }

    /// 这一块卡片的数据状态。非 `Ready` 时标题与页脚照常显示，body 换成一句状态说明，卡片带 `data-state`，加载中另带 `aria-busy`；同一仪表盘里其他卡片不受影响。
    pub fn state(mut self, state: impl IntoClosure<ViewState>) -> Self {
        self.state = state.into_closure();
        self
    }

    /// 读数的取数时刻，标题行右侧显示「更新于」加一个 `<time>`：服务端写到分钟的 UTC 文本，browser runtime 按查看者的时区改写，与 `DateColumn::viewer_time_zone` 同一机制。
    pub fn updated_at(mut self, time: impl IntoClosure<SystemTime>) -> Self {
        self.updated_at = Some(time.into_closure());
        self
    }

    /// 标记读数已过期（例如数据源超时、显示的是上一次的结果）：卡片带 `data-kxed-stale`，更新时间显示数据可能已过期。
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

    fn assemble(
        &self,
        ctx: &ClosureCtx<'_>,
        body: impl RenderSsr,
        shown: WidgetStatus,
        sink: &mut RenderSink<'_>,
    ) {
        let span = self.column_span.get(ctx).clamp(1, MAX_COLUMN_SPAN);
        let WidgetStatus {
            state,
            updated_at: updated,
            stale,
            ..
        } = shown;
        sink.buf.push_static("<section class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::WIDGET.default_classes());
        sink.buf.push_static("\"");
        if span > 1 {
            sink.buf.push_static(" style=\"--kxed-widget-span:");
            sink.buf.push_u64(u64::from(span));
            sink.buf.push_static("\"");
        }
        if let Some(name) = status::state_name(&state) {
            sink.buf.push_static(" data-state=\"");
            sink.buf.push_attr_escaped(name);
            sink.buf.push_static("\"");
        }
        if state == ViewState::Loading {
            sink.buf.push_static(" aria-busy=\"true\"");
        }
        if stale {
            sink.buf.push_static(" data-kxed-stale=\"true\"");
        }
        if let Some(push) = self.push_transport {
            sink.buf.push_static(" data-livecell-push=\"");
            sink.buf.push_attr_escaped(push.as_str());
            sink.buf.push_static("\"");
        }
        sink.buf.push_static(">");

        self.write_header(ctx, updated, stale, sink);

        let hook_ctx = ctx.render_ctx().map(|render_ctx| {
            match (self.id.as_deref(), render_ctx.hook_runtime()) {
                (Some(widget_id), Some(runtime)) => {
                    render_ctx.with_hook_ambient(runtime.ambient().with_widget(widget_id))
                }
                _ => *render_ctx,
            }
        });
        let payload = HookPayload::Widget {
            kind: self.kind.unwrap_or("widget"),
        };
        sink.buf.push_static("<div class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::WIDGET_BODY.default_classes());
        sink.buf.push_static("\">");
        if let Some(rc) = hook_ctx.as_ref() {
            rc.render_hook_to(DashboardHook::WidgetBodyBefore, payload, sink);
        }
        body.render_to(sink);
        sink.buf.push_static("</div>");

        if let Some(content) = &self.footer {
            sink.buf.push_static("<div class=\"");
            sink.buf
                .push_attr_escaped(ElementKind::WIDGET_FOOTER.default_classes());
            sink.buf.push_static("\">");
            content.render_schema(ctx, sink);
            sink.buf.push_static("</div>");
        }
        if let Some(rc) = hook_ctx.as_ref() {
            rc.render_hook_to(DashboardHook::WidgetFooterAfter, payload, sink);
        }
        sink.buf.push_static("</section>");
        push_style(sink, super::chrome_style());
    }

    /// 更新时间是标题行右侧的次要文字，排在 extra 之前，不单独占一条页脚。
    fn write_header(
        &self,
        ctx: &ClosureCtx<'_>,
        updated: Option<SystemTime>,
        stale: bool,
        sink: &mut RenderSink<'_>,
    ) {
        let heading = self.heading.as_ref().map(|heading| heading.get(ctx));
        let description = self
            .description
            .as_ref()
            .map(|description| description.get(ctx));
        let has_note = status::has_freshness(updated, stale);
        let has_extra = has_note || self.extra.is_some();
        if heading.is_none() && description.is_none() && !has_extra {
            return;
        }
        sink.buf.push_static("<div class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::WIDGET_HEADER.default_classes());
        sink.buf.push_static("\">");
        if let Some(heading) = heading {
            sink.buf.push_static("<h2 class=\"");
            sink.buf
                .push_attr_escaped(ElementKind::WIDGET_HEADING.default_classes());
            sink.buf.push_static("\">");
            sink.buf.push_escaped(&heading);
            sink.buf.push_static("</h2>");
        }
        if let Some(description) = description {
            sink.buf.push_static("<p class=\"");
            sink.buf
                .push_attr_escaped(ElementKind::WIDGET_DESCRIPTION.default_classes());
            sink.buf.push_static("\">");
            sink.buf.push_escaped(&description);
            sink.buf.push_static("</p>");
        }
        if has_extra {
            sink.buf.push_static("<div class=\"kxed-widget-extra\">");
            if has_note {
                status::write_freshness(ctx, updated, stale, sink);
            }
            if let Some(extra) = &self.extra {
                extra.render_schema(ctx, sink);
            }
            sink.buf.push_static("</div>");
        }
        sink.buf.push_static("</div>");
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
            pub fn visible(mut self, visible: impl $crate::sdui::IntoClosure<bool>) -> Self {
                self.chrome = std::mem::take(&mut self.chrome).visible(visible);
                self
            }
            pub fn hidden(self) -> Self {
                self.hidden_if(true)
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
