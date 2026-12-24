//! 页面外壳：标题、副标题与页头动作。四个 Resource 页面与仪表盘共用它，页面之间的差别只在 body。

use crate::hooks::{HookPayload, PageHook};
use crate::sdui::schema::{ElementKind, PositionDefault, SchemaComponent, SchemaNode};
use crate::sdui::{
    push_style, view, HtmlBuffer, Lazy, PreEscaped, RenderCtx, RenderSink, RenderSsr, SchemaRender,
    Style,
};

/// 页面 chrome。`heading` 是页面主标题，`title` 是文档标题：组件改不了 `<head>`，首屏 `<title>` 由宿主调用 `Layout::document` 时按 `document_title` 写入，SPA 换页时页根上的 `data-kxed-title` 带着同一份文案，宿主脚本据此同步浏览器标题。
#[derive(Clone, Default)]
pub struct ResourcePage {
    title: Option<String>,
    heading: String,
    subheading: Option<String>,
    status: Option<SchemaNode>,
    meta: Vec<String>,
    actions: Vec<SchemaNode>,
    embedded: bool,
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
            status: None,
            meta: Vec::new(),
            actions: Vec::new(),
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
    }

    /// 标题右侧的状态标记，放状态 Badge 一类的内容，副标题仍是标题下方的纯文字说明。
    pub fn status(mut self, status: impl SchemaComponent) -> Self {
        self.status = Some(SchemaNode::component(status));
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
        let title = self.title.as_deref();
        view! {
            <section class={page_class} data-kxed-title={title}>
                {Lazy::new(|s| {
                    ctx.render_hook_to(PageHook::PageStart, HookPayload::Page, s);
                    if with_header {
                        self.render_header(ctx, s);
                    }
                })}
                <div class={body_class}>{&body}</div>
                {Lazy::new(|s| {
                    ctx.render_hook_to(PageHook::PageEnd, HookPayload::Page, s);
                })}
            </section>
        }
        .render_to(sink);
        push_style(sink, crate::sdui::style!(file: "assets/resource.css"));
    }

    fn render_header(&self, ctx: &RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        ctx.render_hook_to(PageHook::HeaderBefore, HookPayload::Page, sink);
        let mut before_buf = HtmlBuffer::new();
        let has_before = {
            let mut hook_sink = RenderSink::new(&mut before_buf, sink.assets);
            ctx.render_hook_to(
                PageHook::HeaderActionsBefore,
                HookPayload::Page,
                &mut hook_sink,
            )
        };
        let mut after_buf = HtmlBuffer::new();
        let has_after = {
            let mut hook_sink = RenderSink::new(&mut after_buf, sink.assets);
            ctx.render_hook_to(
                PageHook::HeaderActionsAfter,
                HookPayload::Page,
                &mut hook_sink,
            )
        };
        let before_html = before_buf.into_string();
        let after_html = after_buf.into_string();
        let before_ref = before_html.as_str();
        let after_ref = after_html.as_str();
        let show_actions = !self.actions.is_empty() || has_before || has_after;
        let header_class = ElementKind::RESOURCE_PAGE_HEADER.default_classes();
        let headings_class = ElementKind::RESOURCE_PAGE_HEADINGS.default_classes();
        let heading_class = ElementKind::RESOURCE_PAGE_HEADING.default_classes();
        let status_class = ElementKind::RESOURCE_PAGE_STATUS.default_classes();
        let subheading_class = ElementKind::RESOURCE_PAGE_SUBHEADING.default_classes();
        let meta_class = ElementKind::RESOURCE_PAGE_META.default_classes();
        let actions_class = ElementKind::RESOURCE_PAGE_ACTIONS.default_classes();
        let heading = self.heading.as_str();
        let subheading = self.subheading.as_deref();
        let has_meta = !self.meta.is_empty();
        if self.embedded && !show_actions && !has_meta && subheading.is_none() {
            ctx.render_hook_to(PageHook::HeaderAfter, HookPayload::Page, sink);
            return;
        }
        view! {
            <header class={header_class}>
                @if !self.embedded {
                    <div class={headings_class}>
                        <h1 class={heading_class}>{heading}</h1>
                        @if let Some(status) = &self.status {
                            <div class={status_class}>
                                {ctx.render_ref(status)}
                            </div>
                        }
                        @if let Some(subheading) = subheading {
                            <p class={subheading_class}>{subheading}</p>
                        }
                    </div>
                }
                // 页签面板里标题由页签承担，说明文字仍留在左侧，与右侧主操作同一行。
                @if self.embedded {
                    @if let Some(subheading) = subheading {
                        <div class={headings_class}>
                            <p class={subheading_class}>{subheading}</p>
                        </div>
                    }
                }
                @if has_meta {
                    <p class={meta_class}>
                        @for text in &self.meta {
                            <span>{text.as_str()}</span>
                        }
                    </p>
                }
                @if show_actions {
                    <div class={actions_class}>
                        {PreEscaped(before_ref)}
                        {Lazy::new(|s| {
                            let actions_ctx = super::closure_ctx(ctx)
                                .with_render_ctx(ctx)
                                .at_position(PositionDefault::PAGE_HEADER);
                            for action in &self.actions {
                                action.render(&actions_ctx, s);
                            }
                        })}
                        {PreEscaped(after_ref)}
                    </div>
                }
            </header>
        }
        .render_to(sink);
        ctx.render_hook_to(PageHook::HeaderAfter, HookPayload::Page, sink);
    }
}

/// 页面级提示：找不到记录、加载失败与无权访问都用它，文案由调用方给出。
pub fn page_message(message: &str) -> impl crate::View + '_ {
    let class = ElementKind::RESOURCE_PAGE_MESSAGE.default_classes();
    view! {
        <p class={class}>{message}</p>
    }
}
