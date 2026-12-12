use super::hooks::{self, AccountHookNode, AccountHookView};
use super::{workspace, AccountForm, FormBlockNode};
use crate::hooks::AccountHook;
use crate::sdui::schema::SchemaNode;
use crate::sdui::{push_style, view, HeadTag, Lazy, RenderCtx, RenderSink, RenderSsr, Style};
use crate::{Layout, StaticDocumentOptions};

const ACCOUNT_FORM_STYLE: Style = crate::style!(file: "assets/account-form.css");
const ACCOUNT_WORKSPACE_STYLE: Style = crate::style!(file: "assets/account-workspace.css");

type BoxedView = Box<dyn RenderSsr + Send + Sync>;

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

    pub fn with_current(mut self, current: bool) -> Self {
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
    after_cards: Vec<BoxedView>,
    feedback: Option<(String, bool)>,
    styles: Vec<Style>,
    head: Vec<HeadTag>,
    class: String,
    lang: String,
    dir: Option<String>,
    brand: Option<BoxedView>,
    brand_title: Option<String>,
    nav: Option<Vec<AccountNavItem>>,
    workspace: Option<(String, String)>,
    headless: bool,
}

pub(super) enum AccountBlock {
    Form(AccountForm),
    /// 工作区布局里自成一张卡片的内容，`label` 同时是左侧导航的条目。
    Card(String, BoxedView),
    Content(BoxedView),
}

impl AccountPage {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            subheading: None,
            blocks: Vec::new(),
            after_cards: Vec::new(),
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
    pub fn brand(mut self, brand: impl RenderSsr + Send + Sync + 'static) -> Self {
        self.brand = Some(Box::new(brand));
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
        let view = workspace::UserLine::new(display_name, username);
        self.blocks.push(AccountBlock::Content(Box::new(view)));
        self
    }

    pub fn child(mut self, content: impl RenderSsr + Send + Sync + 'static) -> Self {
        self.blocks.push(AccountBlock::Content(Box::new(content)));
        self
    }

    pub fn prepend_child(mut self, content: impl RenderSsr + Send + Sync + 'static) -> Self {
        self.blocks
            .insert(0, AccountBlock::Content(Box::new(content)));
        self
    }

    /// 在工作区全部卡片 `.kxed-account-cards` 之后独立渲染的内容（不会塞进最后一张卡片内部）。
    pub fn after_cards(mut self, content: impl RenderSsr + Send + Sync + 'static) -> Self {
        self.after_cards.push(Box::new(content));
        self
    }

    /// 自成一张卡片的内容。单表单页里它与 `child` 一样直接写进正文。
    pub fn card(
        mut self,
        label: impl Into<String>,
        content: impl RenderSsr + Send + Sync + 'static,
    ) -> Self {
        self.blocks
            .push(AccountBlock::Card(label.into(), Box::new(content)));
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

    /// 渲染为独立静态 HTML 文档（无 `Layout` 时使用默认 `Layout::new()` 并内联核心样式，保证无 `LivecellPlugin` 场景也可正常渲染）。
    pub fn document(self, csrf: &str) -> String {
        self.document_with_options(&Layout::new(), csrf, true, None, "")
    }

    /// 经宿主 `Layout::static_document` 渲染静态 HTML 文档，自动共享 `title_suffix`、`favicon`、`PageHead`、`STYLE_CSS` 与 `theme.js`。
    pub fn document_with_layout(self, layout: &Layout, csrf: &str) -> String {
        self.document_with_options(layout, csrf, false, None, "")
    }

    /// 携带 `RenderCtx`（含 `RenderHookRuntime`）经 `Layout::static_document` 渲染静态 HTML 文档，触发全部 `AccountHook`/`PageHook`/`DocumentHook`。
    pub fn document_with_ctx(
        self,
        layout: &Layout,
        csrf: &str,
        inline_core_styles: bool,
        ctx: &RenderCtx<'_>,
        base: &str,
    ) -> String {
        self.document_with_options(layout, csrf, inline_core_styles, Some(ctx), base)
    }

    /// 仅渲染账户工作区正文（卡片流与表单，不含独立顶栏/侧栏），供直接嵌入 `PanelFrame` 或降级 `PanelLayout`。
    pub fn render_panel_body(self, csrf: &str, sink: &mut RenderSink<'_>) {
        self.render_panel_body_inner(csrf, None, "", sink);
    }

    /// 携带 `RenderCtx` 渲染账户工作区正文并触发 `AccountHook::PageBefore/PageAfter` 等槽位。
    pub fn render_panel_body_with_ctx(
        self,
        csrf: &str,
        ctx: &RenderCtx<'_>,
        base: &str,
        sink: &mut RenderSink<'_>,
    ) {
        self.render_panel_body_inner(csrf, Some(ctx), base, sink);
    }

    fn render_panel_body_inner(
        self,
        csrf: &str,
        ctx: Option<&RenderCtx<'_>>,
        base: &str,
        sink: &mut RenderSink<'_>,
    ) {
        push_style(sink, ACCOUNT_FORM_STYLE);
        for style in self.styles {
            push_style(sink, style);
        }
        let hook_view = ctx.map(|c| AccountHookView::new(c, base, csrf));
        workspace::render_cards(
            self.subheading.as_deref(),
            self.feedback.as_ref(),
            &self.blocks,
            &self.after_cards,
            csrf,
            &self.lang,
            hook_view,
            sink,
        );
    }

    fn document_with_options(
        self,
        layout: &Layout,
        csrf: &str,
        inline_core_styles: bool,
        ctx: Option<&RenderCtx<'_>>,
        base: &str,
    ) -> String {
        let has_workspace = self.workspace.is_some();
        let mut extra_styles = Vec::with_capacity(self.styles.len() + 2);
        extra_styles.push(ACCOUNT_FORM_STYLE);
        if has_workspace {
            extra_styles.push(ACCOUNT_WORKSPACE_STYLE);
        }
        extra_styles.extend(self.styles);
        let hook_meta = hooks::document_hook_meta(ctx);
        let title = self.title;
        let lang = self.lang;
        let dir = self.dir;
        let head = self.head;
        let class = self.class;
        let mut options = StaticDocumentOptions::new(&title)
            .with_lang(&lang)
            .with_body_class("kxed-account-body")
            .with_scripts(false)
            .with_inline_core_styles(inline_core_styles)
            .with_extra_styles(&extra_styles)
            .with_extra_head(&head);
        if let Some(dir) = dir.as_deref() {
            options = options.with_dir(dir);
        }
        if let Some(meta) = hook_meta.as_ref() {
            options = options.with_hook_meta(meta);
        }

        let wrapper_class = if class.is_empty() {
            "kxed-account-page".to_owned()
        } else {
            format!("kxed-account-page {class}")
        };
        let hook_view = ctx.map(|c| AccountHookView::new(c, base, csrf));

        match self.workspace {
            Some(back) => {
                let subheading = self.subheading;
                let brand = self.brand;
                let brand_title = self.brand_title;
                let nav = self.nav;
                let feedback = self.feedback;
                let blocks = self.blocks;
                let after_cards = self.after_cards;
                let wrapper_class_ref = wrapper_class.as_str();
                let title_ref = title.as_str();
                let subheading_ref = subheading.as_deref();
                let brand_ref = brand.as_deref();
                let brand_title_ref = brand_title.as_deref();
                let nav_ref = nav.as_deref();
                let back_href = back.0.as_str();
                let back_label = back.1.as_str();
                let feedback_ref = feedback.as_ref();
                let blocks_ref = blocks.as_slice();
                let after_cards_ref = after_cards.as_slice();
                let lang_ref = lang.as_str();
                let body = Lazy(|sink: &mut RenderSink<'_>| {
                    view! {
                        <div class={wrapper_class_ref}>
                            {Lazy::new(|s| {
                                workspace::render(
                                    workspace::Parts {
                                        title: title_ref,
                                        subheading: subheading_ref,
                                        brand: brand_ref,
                                        brand_title: brand_title_ref,
                                        nav: nav_ref,
                                        back: (back_href, back_label),
                                        feedback: feedback_ref,
                                    },
                                    blocks_ref,
                                    after_cards_ref,
                                    csrf,
                                    lang_ref,
                                    hook_view,
                                    s,
                                );
                            })}
                        </div>
                    }
                    .render_to(sink);
                });
                layout.static_document(options, body)
            }
            None => {
                let heading = (!self.headless).then_some(title.as_str());
                let mut page =
                    hooks::single_page(heading, self.subheading, self.brand, self.feedback);
                if ctx.is_some() {
                    page = page.child(AccountHookNode {
                        slot: AccountHook::PageBefore,
                        base: base.to_owned(),
                        csrf: csrf.to_owned(),
                    });
                }
                for (index, block) in self.blocks.into_iter().enumerate() {
                    match block {
                        AccountBlock::Form(form) => {
                            page = page.child(FormBlockNode {
                                form,
                                csrf: csrf.to_owned(),
                                index,
                                lang: lang.clone(),
                                base: base.to_owned(),
                            });
                        }
                        AccountBlock::Card(_, view) | AccountBlock::Content(view) => {
                            page = page.child(SchemaNode::view(view));
                        }
                    }
                }
                for view in self.after_cards {
                    page = page.child(SchemaNode::view(view));
                }
                if ctx.is_some() {
                    page = page.child(AccountHookNode {
                        slot: AccountHook::PageAfter,
                        base: base.to_owned(),
                        csrf: csrf.to_owned(),
                    });
                }
                let wrapper_class_ref = wrapper_class.as_str();
                let page_ref = &page;
                let body = Lazy(|sink: &mut RenderSink<'_>| {
                    view! {
                        <div class={wrapper_class_ref}>
                            {Lazy::new(|s| hooks::render_single_page(page_ref, ctx, s))}
                        </div>
                    }
                    .render_to(sink);
                });
                layout.static_document(options, body)
            }
        }
    }
}
