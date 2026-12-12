//! 页面外壳：标题、副标题与页头动作。四个 Resource 页面与仪表盘共用它，页面之间的差别只在 body。

use crate::hooks::{HookPayload, PageHook};
use crate::sdui::schema::{ElementKind, SchemaComponent, SchemaNode};
use crate::sdui::{
    push_style, HtmlBuffer, Lazy, RenderCtx, RenderSink, RenderSsr, SchemaRender, Style,
};

/// 页面 chrome。`heading` 是页面主标题，`title` 是文档标题：组件改不了 `<head>`，首屏 `<title>` 由宿主调用 `Layout::document` 时按 `document_title` 写入，SPA 换页时页根上的 `data-kxed-title` 带着同一份文案，宿主脚本据此同步浏览器标题。
#[derive(Clone, Default)]
pub struct ResourcePage {
    title: Option<String>,
    heading: String,
    subheading: Option<String>,
    status: Option<SchemaNode>,
    actions: Vec<SchemaNode>,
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
            actions: Vec::new(),
        }
    }

    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn heading(mut self, heading: impl Into<String>) -> Self {
        self.heading = heading.into();
        self
    }

    pub fn subheading(mut self, subheading: impl Into<String>) -> Self {
        self.subheading = Some(subheading.into());
        self
    }

    /// 标题右侧的状态标记，放状态 Badge 一类的内容，副标题仍是标题下方的纯文字说明。
    pub fn status(mut self, status: impl SchemaComponent) -> Self {
        self.status = Some(SchemaNode::component(status));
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

    pub fn render(&self, ctx: &RenderCtx<'_>, body: impl RenderSsr, sink: &mut RenderSink<'_>) {
        let inner = Self::inner_ctx(ctx);
        self.shell(&inner, true, body, sink);
    }

    /// 整页结论（记录不存在、无权访问）只画 body：结果页自带标题，页头再写一遍页面标题只会重复；文档标题与 `data-kxed-title` 照常带上。
    pub fn render_outcome(
        &self,
        ctx: &RenderCtx<'_>,
        body: impl RenderSsr,
        sink: &mut RenderSink<'_>,
    ) {
        let inner = Self::inner_ctx(ctx);
        self.shell(
            &inner,
            false,
            Lazy(|body_sink: &mut RenderSink<'_>| {
                inner.render_hook_to(PageHook::ErrorPageBefore, HookPayload::Page, body_sink);
                body.render_to(body_sink);
                inner.render_hook_to(PageHook::ErrorPageAfter, HookPayload::Page, body_sink);
            }),
            sink,
        );
    }

    fn inner_ctx<'a>(ctx: &RenderCtx<'a>) -> RenderCtx<'a> {
        match ctx.hook_runtime() {
            Some(rt) => ctx.with_hook_ambient(rt.ambient().with_inner_page(true)),
            None => *ctx,
        }
    }

    fn shell(
        &self,
        ctx: &RenderCtx<'_>,
        with_header: bool,
        body: impl RenderSsr,
        sink: &mut RenderSink<'_>,
    ) {
        sink.buf.push_static("<section class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::RESOURCE_PAGE.default_classes());
        sink.buf.push_static("\"");
        if let Some(title) = &self.title {
            sink.buf.push_static(" data-kxed-title=\"");
            sink.buf.push_attr_escaped(title);
            sink.buf.push_static("\"");
        }
        sink.buf.push_static(">");
        ctx.render_hook_to(PageHook::PageStart, HookPayload::Page, sink);
        if with_header {
            self.render_header(ctx, sink);
        }
        sink.buf.push_static("<div class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::RESOURCE_PAGE_BODY.default_classes());
        sink.buf.push_static("\">");
        body.render_to(sink);
        sink.buf.push_static("</div>");
        ctx.render_hook_to(PageHook::PageEnd, HookPayload::Page, sink);
        sink.buf.push_static("</section>");
        push_style(sink, crate::sdui::style!(file: "assets/resource.css"));
    }

    fn render_header(&self, ctx: &RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        ctx.render_hook_to(PageHook::HeaderBefore, HookPayload::Page, sink);
        sink.buf.push_static("<header class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::RESOURCE_PAGE_HEADER.default_classes());
        sink.buf.push_static("\"><div class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::RESOURCE_PAGE_HEADINGS.default_classes());
        sink.buf.push_static("\"><h1 class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::RESOURCE_PAGE_HEADING.default_classes());
        sink.buf.push_static("\">");
        sink.buf.push_escaped(&self.heading);
        sink.buf.push_static("</h1>");
        if let Some(status) = &self.status {
            sink.buf.push_static("<div class=\"");
            sink.buf
                .push_attr_escaped(ElementKind::RESOURCE_PAGE_STATUS.default_classes());
            sink.buf.push_static("\">");
            ctx.render(status.clone(), sink);
            sink.buf.push_static("</div>");
        }
        if let Some(subheading) = &self.subheading {
            sink.buf.push_static("<p class=\"");
            sink.buf
                .push_attr_escaped(ElementKind::RESOURCE_PAGE_SUBHEADING.default_classes());
            sink.buf.push_static("\">");
            sink.buf.push_escaped(subheading);
            sink.buf.push_static("</p>");
        }
        sink.buf.push_static("</div>");
        let mut before_buf = HtmlBuffer::new();
        let has_before = {
            let mut hook_sink = RenderSink::new(&mut before_buf, sink.assets);
            ctx.render_hook_to(PageHook::HeaderActionsBefore, HookPayload::Page, &mut hook_sink)
        };
        let mut after_buf = HtmlBuffer::new();
        let has_after = {
            let mut hook_sink = RenderSink::new(&mut after_buf, sink.assets);
            ctx.render_hook_to(PageHook::HeaderActionsAfter, HookPayload::Page, &mut hook_sink)
        };
        if !self.actions.is_empty() || has_before || has_after {
            sink.buf.push_static("<div class=\"");
            sink.buf
                .push_attr_escaped(ElementKind::RESOURCE_PAGE_ACTIONS.default_classes());
            sink.buf.push_static("\">");
            sink.buf.push_raw(before_buf.as_str());
            for action in &self.actions {
                ctx.render(action.clone(), sink);
            }
            sink.buf.push_raw(after_buf.as_str());
            sink.buf.push_static("</div>");
        }
        sink.buf.push_static("</header>");
        ctx.render_hook_to(PageHook::HeaderAfter, HookPayload::Page, sink);
    }
}

/// 页面级提示：找不到记录、加载失败与无权访问都用它，文案由调用方给出。
pub fn page_message(message: &str, sink: &mut RenderSink<'_>) {
    sink.buf.push_static("<p class=\"");
    sink.buf
        .push_attr_escaped(ElementKind::RESOURCE_PAGE_MESSAGE.default_classes());
    sink.buf.push_static("\">");
    sink.buf.push_escaped(message);
    sink.buf.push_static("</p>");
}
