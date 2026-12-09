use super::{workspace, AccountForm};
use crate::sdui::{
    AssetSource, Assets, HeadTag, Html, HtmlBody, HtmlDiv, HtmlHead, HtmlHtml, HtmlLink, HtmlMeta,
    HtmlP, HtmlStyle, HtmlTitle, SimplePage, Style, ToHtml,
};

/// 工作区左侧导航条目，支持页内锚点与跨页链接。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountNavItem {
    pub label: String,
    pub href: String,
    pub current: bool,
    pub divider_before: bool,
}

impl AccountNavItem {
    pub fn new(label: impl Into<String>, href: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            href: href.into(),
            current: false,
            divider_before: false,
        }
    }

    pub fn current(mut self, current: bool) -> Self {
        self.current = current;
        self
    }

    pub fn divider_before(mut self) -> Self {
        self.divider_before = true;
        self
    }
}

pub struct AccountPage {
    title: String,
    subheading: Option<String>,
    blocks: Vec<AccountBlock>,
    feedback: Option<(String, bool)>,
    styles: Vec<Style>,
    head: Vec<HeadTag>,
    class: String,
    lang: String,
    dir: Option<String>,
    brand: Option<Html>,
    brand_title: Option<String>,
    nav: Option<Vec<AccountNavItem>>,
    workspace: Option<(String, String)>,
    headless: bool,
}

pub(super) enum AccountBlock {
    Form(AccountForm),
    /// 工作区布局里自成一张卡片的内容，`label` 同时是左侧导航的条目。
    Card(String, Html),
    Content(Html),
}

impl AccountPage {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            subheading: None,
            blocks: Vec::new(),
            feedback: None,
            styles: Vec::new(),
            head: Vec::new(),
            class: String::new(),
            lang: "en".to_string(),
            dir: None,
            brand: None,
            brand_title: None,
            nav: None,
            workspace: None,
            headless: false,
        }
    }

    /// 面板顶部不写页面标题，`new` 给的标题只作文档标题。正文自带标题的页面（结果页）用它，避免同一句话出现两次。
    pub fn headless(mut self) -> Self {
        self.headless = true;
        self
    }

    /// 标题下的一段说明，写在反馈与表单之前。
    pub fn subheading(mut self, subheading: impl Into<String>) -> Self {
        self.subheading = Some(subheading.into());
        self
    }

    /// 品牌标识：单表单页写在面板顶部，工作区布局写在顶栏左侧。内容由使用者给出。
    pub fn brand(mut self, brand: Html) -> Self {
        self.brand = Some(brand);
        self
    }

    /// 宿主未配置自定义品牌时，工作区顶栏左侧展示的兜底品牌标题。
    pub fn brand_title(mut self, title: impl Into<String>) -> Self {
        self.brand_title = Some(title.into());
        self
    }

    /// 显式指定工作区左侧导航条目（支持页内锚点与跨页子路由），替代从卡片标题自动推导。
    pub fn nav(mut self, items: Vec<AccountNavItem>) -> Self {
        self.nav = Some(items);
        self
    }

    /// 切成工作区布局：顶栏带品牌与「返回」入口，正文是左侧分组导航加右侧一组卡片，保持与宿主应用一致的品牌与导航语境。
    pub fn workspace(
        mut self,
        back_href: impl Into<String>,
        back_label: impl Into<String>,
    ) -> Self {
        self.workspace = Some((back_href.into(), back_label.into()));
        self
    }

    pub fn form(mut self, form: AccountForm) -> Self {
        self.blocks.push(AccountBlock::Form(form));
        self
    }

    /// 标题下的当前用户：首字头像、显示名与 `@用户名`；显示名为空时只写用户名。
    pub fn user(mut self, display_name: &str, username: &str) -> Self {
        let html = workspace::user_line(display_name, username);
        self.blocks.push(AccountBlock::Content(html));
        self
    }

    pub fn child(mut self, html: Html) -> Self {
        self.blocks.push(AccountBlock::Content(html));
        self
    }

    /// 自成一张卡片的内容。单表单页里它与 `child` 一样直接写进正文。
    pub fn card(mut self, label: impl Into<String>, html: Html) -> Self {
        self.blocks.push(AccountBlock::Card(label.into(), html));
        self
    }

    pub fn error(mut self, message: impl Into<String>) -> Self {
        self.feedback = Some((message.into(), true));
        self
    }

    pub fn notice(mut self, message: impl Into<String>) -> Self {
        self.feedback = Some((message.into(), false));
        self
    }

    pub fn style(mut self, style: Style) -> Self {
        self.styles.push(style);
        self
    }

    /// 宿主交来的 head 元素，按添加顺序写在样式之后，例如 `Layout::theme_script()` 让页面跟随访客选过的明暗方案。
    pub fn head(mut self, tag: HeadTag) -> Self {
        self.head.push(tag);
        self
    }

    pub fn class(mut self, class: impl Into<String>) -> Self {
        self.class = class.into();
        self
    }

    pub fn lang(mut self, lang: impl Into<String>) -> Self {
        self.lang = lang.into();
        self
    }

    pub fn dir(mut self, dir: impl Into<String>) -> Self {
        self.dir = Some(dir.into());
        self
    }

    pub fn document(self, csrf: &str) -> String {
        let workspace_css = self.workspace_css();
        let feedback = self.feedback.map(|(message, error)| {
            HtmlP::new()
                .class(if error {
                    "kxed-account-error"
                } else {
                    "kxed-account-notice"
                })
                .attr("role", if error { "alert" } else { "status" })
                .child(Html::text(&message))
                .to_html()
        });
        let (page, page_css) = match self.workspace {
            Some(back) => (
                workspace::render(
                    workspace::Parts {
                        title: &self.title,
                        subheading: self.subheading,
                        brand: self.brand,
                        brand_title: self.brand_title,
                        nav: self.nav,
                        back,
                        feedback,
                    },
                    self.blocks,
                    csrf,
                    &self.lang,
                ),
                None,
            ),
            None => {
                let heading = (!self.headless).then_some(self.title.as_str());
                let page = single(heading, self.subheading, self.brand, feedback);
                let lang = self.lang.as_str();
                let page =
                    page.children(self.blocks.into_iter().enumerate().map(|(index, block)| {
                        match block {
                            AccountBlock::Form(form) => form.render(csrf, index, lang),
                            AccountBlock::Card(_, html) | AccountBlock::Content(html) => html,
                        }
                    }));
                let html = page.render();
                let css = html.assets().file("account-page.css");
                (html, css)
            }
        };
        let mut head = HtmlHead::new()
            .child(HtmlMeta::new().charset("utf-8"))
            .child(
                HtmlMeta::new()
                    .name("viewport")
                    .content("width=device-width,initial-scale=1"),
            )
            .child(HtmlTitle::new().child(Html::text(&self.title)));
        for css in [
            Assets::livecell().file("tokens.css"),
            Assets::livecell().file("livecell.css"),
            Assets::livecell().file("components.css"),
            Assets::livecell().file("buttons.css"),
            Assets::livecell().file("color.css"),
            page_css,
            Some(include_str!("../../../../assets/account-form.css")),
            workspace_css,
        ]
        .into_iter()
        .flatten()
        {
            head = head.child(HtmlStyle::new().child(Html::dangerously_from_raw(css)));
        }
        for style in self.styles {
            head = match style.source {
                AssetSource::Remote(url) => head.child(HtmlLink::new().rel("stylesheet").href(url)),
                source => {
                    head.child(HtmlStyle::new().child(Html::dangerously_from_raw(source.content())))
                }
            };
        }
        head = head.children(
            self.head
                .iter()
                .filter_map(|tag| tag.to_html().ok())
                .map(Html::dangerously_from_raw),
        );
        let body = HtmlDiv::new()
            .class(format!("kxed-account-page {}", self.class))
            .child(page);
        let dir = self.dir.unwrap_or_else(|| {
            crate::Locale::parse(&self.lang)
                .map_or("ltr", |locale| locale.direction().as_str())
                .to_owned()
        });
        let html = HtmlHtml::new()
            .attr("lang", self.lang)
            .attr("dir", dir)
            .child(head)
            .child(HtmlBody::new().class("kxed-account-body").child(body))
            .to_html();
        format!("<!doctype html>{}", html.__rendered())
    }

    fn workspace_css(&self) -> Option<&'static str> {
        self.workspace
            .is_some()
            .then_some(include_str!("../../../../assets/account-workspace.css"))
    }
}

/// 单表单页的居中面板：登录与两步验证。
fn single(
    heading: Option<&str>,
    subheading: Option<String>,
    brand: Option<Html>,
    feedback: Option<Html>,
) -> SimplePage {
    let mut page = SimplePage::make();
    if let Some(heading) = heading {
        page = page.heading(heading.to_owned());
    }
    if let Some(brand) = brand {
        page = page.brand(brand);
    }
    if let Some(subheading) = subheading {
        page = page.subheading(subheading);
    }
    page.children(feedback)
}
