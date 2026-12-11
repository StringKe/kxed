//! 页面外壳：标题、副标题与页头动作。四个 Resource 页面与仪表盘共用它，页面之间的差别只在 body。

use crate::hooks::{HookPayload, PageHook};
use crate::sdui::schema::{ElementKind, SchemaComponent, SchemaNode};
use crate::sdui::{
    Html, HtmlDiv, HtmlH1, HtmlHeader, HtmlP, HtmlSection, RenderCtx, SchemaRender, Style, ToHtml,
};

/// 页面 chrome。`heading` 是页面主标题，`title` 是文档标题：组件改不了 `<head>`，首屏 `<title>` 由宿主调用 `Layout::document` 时按 `document_title` 写入，SPA 换页时页根上的 `data-kxed-title` 带着同一份文案，宿主脚本据此同步浏览器标题。
#[derive(Clone, Default)]
pub struct ResourcePage {
    title: Option<String>,
    heading: String,
    subheading: Option<String>,
    status: Option<Html>,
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
    pub fn status(mut self, status: Html) -> Self {
        self.status = Some(status);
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

    pub fn render(&self, ctx: &RenderCtx<'_>, body: Html) -> Html {
        let inner = Self::inner_ctx(ctx);
        self.shell(&inner, Some(self.header(&inner)), body)
    }

    /// 整页结论（记录不存在、无权访问）只画 body：结果页自带标题，页头再写一遍页面标题只会重复；文档标题与 `data-kxed-title` 照常带上。
    pub fn render_outcome(&self, ctx: &RenderCtx<'_>, body: Html) -> Html {
        let inner = Self::inner_ctx(ctx);
        let body = wrap_with_slots(
            inner.render_hook(PageHook::ErrorPageBefore, HookPayload::Page),
            body,
            inner.render_hook(PageHook::ErrorPageAfter, HookPayload::Page),
        );
        self.shell(&inner, None, body)
    }

    fn inner_ctx<'a>(ctx: &RenderCtx<'a>) -> RenderCtx<'a> {
        match ctx.hook_runtime() {
            Some(rt) => ctx.with_hook_ambient(rt.ambient().with_inner_page(true)),
            None => *ctx,
        }
    }

    fn shell(&self, ctx: &RenderCtx<'_>, header: Option<Html>, body: Html) -> Html {
        let page_start = ctx.render_hook(PageHook::PageStart, HookPayload::Page);
        let page_end = ctx.render_hook(PageHook::PageEnd, HookPayload::Page);
        let mut section = HtmlSection::new()
            .class(ElementKind::RESOURCE_PAGE.default_classes())
            .children(page_start)
            .children(header)
            .child(
                HtmlDiv::new()
                    .class(ElementKind::RESOURCE_PAGE_BODY.default_classes())
                    .child(body),
            )
            .children(page_end);
        if let Some(title) = &self.title {
            section = section.data("kxed-title", title.clone());
        }
        // 自定义页面直接调用 render 而不经 Resource 页的 styles()，页头样式随外壳一起带上。
        section
            .to_html()
            .style(crate::sdui::style!(file: "assets/resource.css"))
    }

    fn header(&self, ctx: &RenderCtx<'_>) -> Html {
        let mut headings = HtmlDiv::new()
            .class(ElementKind::RESOURCE_PAGE_HEADINGS.default_classes())
            .child(
                HtmlH1::new()
                    .class(ElementKind::RESOURCE_PAGE_HEADING.default_classes())
                    .child(Html::text(&self.heading)),
            );
        if let Some(status) = &self.status {
            headings = headings.child(
                HtmlDiv::new()
                    .class(ElementKind::RESOURCE_PAGE_STATUS.default_classes())
                    .child(status.clone()),
            );
        }
        if let Some(subheading) = &self.subheading {
            headings = headings.child(
                HtmlP::new()
                    .class(ElementKind::RESOURCE_PAGE_SUBHEADING.default_classes())
                    .child(Html::text(subheading)),
            );
        }
        let mut header = HtmlHeader::new()
            .class(ElementKind::RESOURCE_PAGE_HEADER.default_classes())
            .child(headings);
        let actions_before = ctx.render_hook(PageHook::HeaderActionsBefore, HookPayload::Page);
        let actions_after = ctx.render_hook(PageHook::HeaderActionsAfter, HookPayload::Page);
        if !self.actions.is_empty() || !actions_before.is_empty() || !actions_after.is_empty() {
            header = header.child(
                HtmlDiv::new()
                    .class(ElementKind::RESOURCE_PAGE_ACTIONS.default_classes())
                    .children(actions_before)
                    .children(self.actions.iter().map(|action| ctx.render(action.clone())))
                    .children(actions_after),
            );
        }
        wrap_with_slots(
            ctx.render_hook(PageHook::HeaderBefore, HookPayload::Page),
            header.to_html(),
            ctx.render_hook(PageHook::HeaderAfter, HookPayload::Page),
        )
    }
}

fn wrap_with_slots(before: Vec<Html>, center: Html, after: Vec<Html>) -> Html {
    if before.is_empty() && after.is_empty() {
        return center;
    }
    let mut parts = Vec::with_capacity(before.len() + 1 + after.len());
    parts.extend(before);
    parts.push(center);
    parts.extend(after);
    Html::fragment(parts)
}

/// 页面级提示：找不到记录、加载失败与无权访问都用它，文案由调用方给出。
pub fn page_message(message: &str) -> Html {
    HtmlP::new()
        .class(ElementKind::RESOURCE_PAGE_MESSAGE.default_classes())
        .child(Html::text(message))
        .to_html()
}
