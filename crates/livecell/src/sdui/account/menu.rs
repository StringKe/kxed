//! 用户菜单：头像加显示名的触发器，下拉里放若干动作与链接。开合与键盘行为同 SDUI Menu（见 `dropdown`），展开状态只活在浏览器，服务端不感知。

use crate::hooks::{HookPayload, ShellHook};
use crate::sdui::account::assets::menu_assets;
use crate::sdui::account::dropdown::{self, DropdownIds};
use crate::sdui::actions::{action_chrome_builders, ActionChrome, ActionGroupAlignment};
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, IntoClosure, Size};
use crate::sdui::{Action, Html, HtmlButton, HtmlDiv, HtmlHr, HtmlSpan, Link, PostForm, ToHtml};

/// 变体载荷远大于分隔线，装箱后枚举本身只有一个指针宽，`Vec` 不必按最大变体对齐。
enum UserMenuItem {
    Action(Box<Action>),
    Link(Box<Link>),
    PostForm(Box<PostForm>),
    Divider,
}

/// 一个用户菜单。可见性与授权不成立时整个菜单不渲染，菜单内每项再各自判定。
pub struct UserMenu {
    chrome: ActionChrome,
    avatar: Option<Closure<String>>,
    initials: Option<Closure<String>>,
    subtitles: Vec<Closure<String>>,
    items: Vec<UserMenuItem>,
    key: Option<Closure<String>>,
    alignment: ActionGroupAlignment,
}

impl UserMenu {
    pub fn make(display_name: impl IntoClosure<String>) -> Self {
        let mut chrome = ActionChrome::new(display_name);
        chrome.assets = menu_assets();
        Self {
            chrome,
            avatar: None,
            initials: None,
            subtitles: Vec::new(),
            items: Vec::new(),
            key: None,
            alignment: ActionGroupAlignment::default(),
        }
    }

    /// 头像图片地址。地址过不了 scheme 白名单时退回文字头像，不渲染 img。
    pub fn avatar(mut self, url: impl IntoClosure<String>) -> Self {
        self.avatar = Some(url.into_closure());
        self
    }

    /// 没有头像图片时显示的文字头像。缺省从显示名取前两个词的首字母。
    pub fn initials(mut self, initials: impl IntoClosure<String>) -> Self {
        self.initials = Some(initials.into_closure());
        self
    }

    /// 菜单头显示名下方的一段说明文字，例如角色或当前租户；多段以逗号相连，空串不显示。
    pub fn subtitle(mut self, text: impl IntoClosure<String>) -> Self {
        self.subtitles.push(text.into_closure());
        self
    }

    pub fn subtitles<T>(mut self, texts: impl IntoIterator<Item = T>) -> Self
    where
        T: IntoClosure<String>,
    {
        self.subtitles
            .extend(texts.into_iter().map(IntoClosure::into_closure));
        self
    }

    pub fn action(mut self, action: Action) -> Self {
        self.items.push(UserMenuItem::Action(Box::new(
            action
                .extra_attribute("role", "menuitem")
                .extra_attribute("tabindex", "-1"),
        )));
        self
    }

    pub fn link(mut self, link: Link) -> Self {
        self.items.push(UserMenuItem::Link(Box::new(
            link.extra_attribute("role", "menuitem")
                .extra_attribute("tabindex", "-1"),
        )));
        self
    }

    pub fn post_form(mut self, form: PostForm) -> Self {
        self.items.push(UserMenuItem::PostForm(Box::new(
            form.extra_attribute("role", "menuitem")
                .extra_attribute("tabindex", "-1")
                .form_class("kxed-user-menu-form"),
        )));
        self
    }

    pub fn divider(mut self) -> Self {
        self.items.push(UserMenuItem::Divider);
        self
    }

    /// 菜单在页面上的稳定标识，决定面板 id 与 morph 身份；缺省取显示名，同一页上有两个用户菜单时必须给出不同的 key。
    pub fn key(mut self, key: impl IntoClosure<String>) -> Self {
        self.key = Some(key.into_closure());
        self
    }

    pub fn alignment(mut self, alignment: ActionGroupAlignment) -> Self {
        self.alignment = alignment;
        self
    }

    pub fn align_start(self) -> Self {
        self.alignment(ActionGroupAlignment::Start)
    }

    pub fn align_end(self) -> Self {
        self.alignment(ActionGroupAlignment::End)
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        if !self.chrome.is_rendered(ctx) {
            return Html::default();
        }
        let key = self.key.as_ref().map(|key| key.get(ctx));
        let ids = DropdownIds::new(
            ElementKind::USER_MENU.default_classes(),
            key.as_deref().unwrap_or(&self.chrome.label_text(ctx)),
        );
        let mut wrapper =
            dropdown::root(HtmlDiv::new().class(ElementKind::USER_MENU.default_classes()))
                .child(self.trigger(ctx, &ids))
                .child(self.panel(ctx, &ids));
        if let Some(key) = key {
            wrapper = wrapper.data("livecell-key", format!("user-menu:{key}"));
        }
        let html = wrapper.to_html().with_assets(&self.chrome.assets);
        self.chrome
            .wrap_dropdown_tooltip(ctx, &ids.tooltip_key(), html)
    }

    fn trigger(&self, ctx: &ClosureCtx<'_>, ids: &DropdownIds) -> Html {
        let mut attributes = self.chrome.attributes(ctx, ElementKind::USER_MENU_TRIGGER);
        if let Some(id) = self.chrome.dropdown_tooltip_id(ctx, &ids.tooltip_key()) {
            attributes = attributes.aria("describedby", id);
        }
        let mut trigger = dropdown::trigger(HtmlButton::new().with_attributes(attributes), ids)
            .child(self.avatar_html(ctx));
        if !self.chrome.hidden_label.get(ctx) {
            trigger = trigger.child(self.name_html(ctx));
        }
        trigger.to_html()
    }

    /// 菜单头与条目容器都是 `role="none"`：`role="menu"` 的子树与 SDUI Menu 一样只剩 menuitem 与 separator。
    fn panel(&self, ctx: &ClosureCtx<'_>, ids: &DropdownIds) -> HtmlDiv {
        let placement = match self.alignment {
            ActionGroupAlignment::Start => "bottom-start",
            ActionGroupAlignment::End => "bottom-end",
        };
        let mut panel = dropdown::panel(
            HtmlDiv::new()
                .class(ElementKind::USER_MENU_PANEL.default_classes())
                .data("placement", placement),
            ids,
        );
        let profile_before = ctx
            .render_ctx()
            .map(|r| r.render_hook(ShellHook::UserMenuProfileBefore, HookPayload::Shell))
            .unwrap_or_default();
        let profile_after = ctx
            .render_ctx()
            .map(|r| r.render_hook(ShellHook::UserMenuProfileAfter, HookPayload::Shell))
            .unwrap_or_default();
        panel = panel
            .children(profile_before)
            .child(self.header(ctx))
            .children(profile_after)
            .child(
                HtmlDiv::new()
                    .class(ElementKind::USER_MENU_ITEMS.default_classes())
                    .role("none")
                    .children(self.items.iter().map(|item| item.render(ctx))),
            );
        if let Some(style) = self.alignment.style() {
            panel = panel.attr("style", style);
        }
        panel
    }

    fn header(&self, ctx: &ClosureCtx<'_>) -> HtmlDiv {
        let mut header = HtmlDiv::new()
            .class(ElementKind::USER_MENU_HEADER.default_classes())
            .role("none")
            .child(self.name_html(ctx));
        let subtitles = self
            .subtitles
            .iter()
            .map(|text| text.get(ctx))
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>();
        if !subtitles.is_empty() {
            header = header.child(
                HtmlSpan::new()
                    .class(ElementKind::USER_MENU_ROLES.default_classes())
                    .child(Html::text(&subtitles.join(", "))),
            );
        }
        header
    }

    fn name_html(&self, ctx: &ClosureCtx<'_>) -> Html {
        HtmlSpan::new()
            .class(ElementKind::USER_MENU_NAME.default_classes())
            .child(Html::text(&self.chrome.label_text(ctx)))
            .to_html()
    }

    /// 头像取 `Avatar` 的 sm 档几何：图片叠在首字母上，地址不安全、没配或加载失败时露出首字母，触发器的尺寸因此不随用户资料是否齐全而跳动，与顶栏里应用自己放的 sm 档 `Avatar` 同大。
    fn avatar_html(&self, ctx: &ClosureCtx<'_>) -> Html {
        let initials = match &self.initials {
            Some(initials) => initials.get(ctx),
            None => derive_initials(&self.chrome.label_text(ctx)),
        };
        let src = self.avatar.as_ref().map(|url| url.get(ctx));
        crate::sdui::media::decorative_avatar(
            &initials,
            src.as_deref(),
            Size::Sm,
            ElementKind::USER_MENU_AVATAR,
        )
    }
}

impl UserMenuItem {
    fn render(&self, ctx: &ClosureCtx<'_>) -> Html {
        match self {
            Self::Action(action) => action.render_with_context(ctx),
            Self::Link(link) => link.render_with_context(ctx),
            Self::PostForm(form) => form.render_with_context(ctx),
            Self::Divider => HtmlHr::new()
                .class(ElementKind::USER_MENU_DIVIDER.default_classes())
                .role("separator")
                .to_html(),
        }
    }
}

/// 取前两个词的首字母。按 `char` 取而不是按字节，非拉丁显示名不会被切成半个码位。
fn derive_initials(name: &str) -> String {
    name.split_whitespace()
        .filter_map(|word| word.chars().next())
        .take(2)
        .flat_map(char::to_uppercase)
        .collect()
}

action_chrome_builders!(UserMenu);
