//! 页面外壳：标题、副标题与页头动作。四个 Resource 页面与仪表盘共用它，页面之间的差别只在 body。

use crate::hooks::{HookPayload, PageHook};
use crate::sdui::schema::{ElementKind, IntoSchemaSlot, SchemaComponent, SchemaNode, SchemaSlot};
use crate::sdui::{Lazy, PreEscaped, RenderCtx, RenderSink, RenderSsr, Style, push_style, view};

/// 页面 chrome。`heading` 是页面主标题，`title` 是文档标题：组件改不了 `<head>`，首屏 `<title>` 由宿主调用 `Layout::document` 时按 `document_title` 写入，SPA 换页时页根上的 `data-kxed-title` 带着同一份文案，宿主脚本据此同步浏览器标题。
#[derive(Clone, Default)]
pub struct ResourcePage {
    pub(super) title: Option<String>,
    pub(super) heading: String,
    pub(super) subheading: Option<String>,
    pub(super) help: Option<String>,
    pub(super) status: Option<SchemaNode>,
    pub(super) trail: Option<SchemaNode>,
    pub(super) meta: Vec<String>,
    pub(super) actions: Vec<SchemaNode>,
    pub(super) header_override: Option<Option<SchemaSlot>>,
    pub(super) summary: Option<SchemaSlot>,
    pub(super) sidebar: Option<SchemaSlot>,
    pub(super) sidebar_start: bool,
    pub(super) footer: Option<SchemaSlot>,
    pub(super) embedded: bool,
}

impl ResourcePage {
    pub fn styles() -> Vec<Style> {
        vec![crate::sdui::style!(file: "assets/resource.css")]
    }

    pub fn make(heading: impl Into<String>) -> Self {
        Self {
            title: None,
            heading: heading.into(),
            subheading: None,
            help: None,
            status: None,
            trail: None,
            meta: Vec::new(),
            actions: Vec::new(),
            header_override: None,
            summary: None,
            sidebar: None,
            sidebar_start: false,
            footer: None,
            embedded: false,
        }
    }

    value_builders! {
        /// 嵌在页签面板里时标题由页签承担，页头只留动作，页面上不会出现第二个 H1。
        #[must_use]
        embedded() => embedded = true;
        title(title: impl Into<String>) => title = Some(title.into());
        heading(heading: impl Into<String>) => heading = heading.into();
        subheading(subheading: impl Into<String>) => subheading = Some(subheading.into());
        /// 标题后的问号说明，悬停或聚焦时显示。嵌入式页面没有标题，也就不显示。
        help(help: impl Into<String>) => help = Some(help.into());
    }

    /// 标题右侧的状态标记，放状态 Badge 一类的内容，副标题仍是标题下方的纯文字说明。
    pub fn status(mut self, status: impl SchemaComponent) -> Self {
        self.status = Some(SchemaNode::component(status));
        self
    }

    /// 标题与副标题下面的一行小字，放创建与更新这类带 `<time>` 的句子；只放行内内容，窄屏自然折行。嵌入式页面没有标题，也就不显示。
    pub fn trail(mut self, trail: impl SchemaComponent) -> Self {
        self.trail = Some(SchemaNode::component(trail));
        self
    }

    /// 页头右侧的一条次要信息，例如更新时间、更新人，排在动作按钮左边，可多次调用。只收文字，字号和颜色由页头统一给。
    pub fn meta(mut self, text: impl Into<String>) -> Self {
        self.meta.push(text.into());
        self
    }

    /// 页头动作。收任意 schema 组件，`Link` 走 SPA 导航，`Button` 与 `Action` 回传事件。
    pub fn action(mut self, action: impl SchemaComponent) -> Self {
        self.actions.push(SchemaNode::component(action));
        self
    }

    pub fn actions<C>(mut self, actions: impl IntoIterator<Item = C>) -> Self
    where
        C: SchemaComponent,
    {
        self.actions
            .extend(actions.into_iter().map(SchemaNode::component));
        self
    }

    /// 替换默认页头内容（仍保留文档标题与页头前后钩子）。
    pub fn header_slot<M>(mut self, slot: impl IntoSchemaSlot<M>) -> Self {
        self.header_override = Some(Some(slot.into_schema_slot()));
        self
    }

    pub fn without_header(mut self) -> Self {
        self.header_override = Some(None);
        self
    }

    pub fn replace_actions<M>(mut self, slot: impl IntoSchemaSlot<M>) -> Self {
        self.actions = vec![SchemaNode::from(slot.into_schema_slot())];
        self
    }

    pub fn clear_actions(mut self) -> Self {
        self.actions.clear();
        self
    }

    pub fn prepend_actions<M>(mut self, slot: impl IntoSchemaSlot<M>) -> Self {
        self.actions
            .insert(0, SchemaNode::from(slot.into_schema_slot()));
        self
    }

    /// 设置页头下方、正文上方的摘要区块。
    pub fn summary<M>(mut self, slot: impl IntoSchemaSlot<M>) -> Self {
        self.summary = Some(slot.into_schema_slot());
        self
    }

    /// 设置正文右侧侧栏（宽屏双栏，窄屏自动堆叠到主内容下方）。
    pub fn sidebar<M>(mut self, slot: impl IntoSchemaSlot<M>) -> Self {
        self.sidebar = Some(slot.into_schema_slot());
        self.sidebar_start = false;
        self
    }

    /// 设置正文左侧侧栏（宽屏双栏，窄屏自动堆叠）。
    pub fn sidebar_start<M>(mut self, slot: impl IntoSchemaSlot<M>) -> Self {
        self.sidebar = Some(slot.into_schema_slot());
        self.sidebar_start = true;
        self
    }

    pub fn footer<M>(mut self, slot: impl IntoSchemaSlot<M>) -> Self {
        self.footer = Some(slot.into_schema_slot());
        self
    }

    pub fn document_title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    pub fn current_heading(&self) -> &str {
        &self.heading
    }

    pub fn current_subheading(&self) -> Option<&str> {
        self.subheading.as_deref()
    }

    pub fn render<'a, B: RenderSsr>(
        self,
        ctx: RenderCtx<'a>,
        body: B,
    ) -> impl RenderSsr + use<'a, B> {
        let inner = Self::inner_ctx(&ctx);
        Lazy::new(move |sink| self.shell(&inner, true, &body, sink))
    }

    /// 结果页自带标题，省略页头，保留文档标题与错误页钩子。
    pub fn render_outcome<'a, B: RenderSsr>(
        self,
        ctx: RenderCtx<'a>,
        body: B,
    ) -> impl RenderSsr + use<'a, B> {
        let inner = Self::inner_ctx(&ctx);
        Lazy::new(move |sink| {
            let content = Lazy::new(|s| {
                inner.render_hook_to(PageHook::ErrorPageBefore, HookPayload::Page, s);
                s.render(&body);
                inner.render_hook_to(PageHook::ErrorPageAfter, HookPayload::Page, s);
            });
            self.shell(&inner, false, content, sink);
        })
    }

    pub(super) fn inner_ctx<'a>(ctx: &RenderCtx<'a>) -> RenderCtx<'a> {
        match ctx.hook_runtime() {
            Some(rt) => ctx.with_hook_ambient(rt.ambient().with_inner_page(true)),
            None => *ctx,
        }
    }

    pub(super) fn shell(
        &self,
        ctx: &RenderCtx<'_>,
        with_header: bool,
        body: impl RenderSsr,
        sink: &mut RenderSink<'_>,
    ) {
        let page_class = ElementKind::RESOURCE_PAGE.default_classes();
        let body_class = ElementKind::RESOURCE_PAGE_BODY.default_classes();
        let summary_class = ElementKind::RESOURCE_PAGE_SUMMARY.default_classes();
        let layout_class = ElementKind::RESOURCE_PAGE_LAYOUT.default_classes();
        let main_class = ElementKind::RESOURCE_PAGE_MAIN.default_classes();
        let sidebar_class = ElementKind::RESOURCE_PAGE_SIDEBAR.default_classes();
        let footer_class = ElementKind::RESOURCE_PAGE_FOOTER.default_classes();
        let title = self.title.as_deref();
        let sidebar_side = if self.sidebar_start { "start" } else { "end" };
        let has_sidebar = with_header && self.sidebar.is_some();
        let render_sidebar = |s: &mut RenderSink<'_>| {
            if let Some(sidebar) = &self.sidebar {
                let c = super::closure_ctx(ctx).with_render_ctx(ctx);
                sidebar.render_non_empty(&c, s, |html, out| {
                    view! {
                        <aside class={sidebar_class} data-kxed-page-slot="sidebar">
                            {PreEscaped(html)}
                        </aside>
                    }
                    .render_to(out);
                });
            }
        };
        view! {
            <section class={page_class} data-kxed-title={title}>
                {Lazy::new(|s| {
                    ctx.render_hook_to(PageHook::PageStart, HookPayload::Page, s);
                    if with_header {
                        self.render_header(ctx, s);
                        if let Some(summary) = &self.summary {
                            let c = super::closure_ctx(ctx).with_render_ctx(ctx);
                            summary.render_non_empty(&c, s, |html, out| {
                                view! {
                                    <div class={summary_class} data-kxed-page-slot="summary">
                                        {PreEscaped(html)}
                                    </div>
                                }
                                .render_to(out);
                            });
                        }
                    }
                })}
                @if has_sidebar {
                    <div class={layout_class} data-sidebar={sidebar_side}>
                        @if self.sidebar_start {
                            {Lazy::new(|s| render_sidebar(s))}
                        }
                        <div class={main_class}>{&body}</div>
                        @if !self.sidebar_start {
                            {Lazy::new(|s| render_sidebar(s))}
                        }
                    </div>
                } else {
                    <div class={body_class}>{&body}</div>
                }
                {Lazy::new(|s| {
                    if with_header && let Some(footer) = &self.footer {
                        let c = super::closure_ctx(ctx).with_render_ctx(ctx);
                        footer.render_non_empty(&c, s, |html, out| {
                            view! {
                                <footer class={footer_class} data-kxed-page-slot="footer">
                                    {PreEscaped(html)}
                                </footer>
                            }
                            .render_to(out);
                        });
                    }
                    ctx.render_hook_to(PageHook::PageEnd, HookPayload::Page, s);
                })}
            </section>
        }
        .render_to(sink);
        push_style(sink, crate::sdui::style!(file: "assets/resource.css"));
    }
}

/// 页面级提示：找不到记录、加载失败与无权访问都用它，文案由调用方给出。
pub fn page_message(message: &str) -> impl crate::View + '_ {
    let class = ElementKind::RESOURCE_PAGE_MESSAGE.default_classes();
    view! {
        <p class={class}>{message}</p>
    }
}
