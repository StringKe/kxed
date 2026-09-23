//! 页面外壳：标题、副标题与页头动作。四个 Resource 页面与仪表盘共用它，
//! 页面之间的差别只在 body。

use crate::schema::{ElementKind, SchemaComponent, SchemaNode};
use crate::{
    Html, HtmlDiv, HtmlH1, HtmlHeader, HtmlP, HtmlSection, RenderContext, SchemaRender, Style,
    ToHtml,
};

/// 页面 chrome。`heading` 是页面主标题，`title` 是文档标题：组件改不了 `<head>`，首屏
/// `<title>` 由宿主调用 `Layout::document` 时按 `document_title` 写入，SPA 换页时页根上的
/// `data-kxed-title` 带着同一份文案，宿主脚本据此同步浏览器标题。
#[derive(Clone, Default)]
pub struct ResourcePage {
    title: Option<String>,
    heading: String,
    subheading: Option<String>,
    actions: Vec<SchemaNode>,
}

impl ResourcePage {
    pub fn styles() -> Vec<Style> {
        vec![crate::style!(file: "assets/resource.css")]
    }

    pub fn new(heading: impl Into<String>) -> Self {
        Self {
            title: None,
            heading: heading.into(),
            subheading: None,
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

    pub fn render(&self, context: &RenderContext<'_>, body: Html) -> Html {
        let mut section = HtmlSection::new()
            .class(ElementKind::RESOURCE_PAGE.default_classes())
            .child(self.header(context))
            .child(
                HtmlDiv::new()
                    .class(ElementKind::RESOURCE_PAGE_BODY.default_classes())
                    .child(body),
            );
        if let Some(title) = &self.title {
            section = section.data("kxed-title", title.clone());
        }
        section.to_html()
    }

    fn header(&self, context: &RenderContext<'_>) -> Html {
        let mut headings = HtmlDiv::new()
            .class(ElementKind::RESOURCE_PAGE_HEADINGS.default_classes())
            .child(
                HtmlH1::new()
                    .class(ElementKind::RESOURCE_PAGE_HEADING.default_classes())
                    .child(Html::text(&self.heading)),
            );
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
        if !self.actions.is_empty() {
            header = header.child(
                HtmlDiv::new()
                    .class(ElementKind::RESOURCE_PAGE_ACTIONS.default_classes())
                    .children(
                        self.actions
                            .iter()
                            .map(|action| context.render(action.clone())),
                    ),
            );
        }
        header.to_html()
    }
}

/// 页面级提示：找不到记录、加载失败与无权访问都用它，文案由调用方给出。
pub fn page_message(message: &str) -> Html {
    HtmlP::new()
        .class(ElementKind::RESOURCE_PAGE_MESSAGE.default_classes())
        .child(Html::text(message))
        .to_html()
}
