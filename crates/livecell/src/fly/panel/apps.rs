//! 侧栏多应用切换器：配合多后台 SSO（`FlySsoConfig`）在多个 Fly 后台之间跳转。
//! 链接一律走浏览器原生整页跳转（不挂 `data-livecell-navigate`），避免跨应用 Livecell 拦截导致卡死；未配置时返回 `None`，零 DOM 变化。

use crate::fly::i18n;
use crate::sdui::account::dropdown::{self, DropdownIds};
use crate::sdui::elements::{HtmlA, HtmlButton, HtmlDiv, HtmlP, HtmlSpan, ToHtml};
use crate::sdui::{Assets, Html, RenderCtx};

/// 侧栏多应用切换器里的一个应用入口。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppLink {
    name: String,
    url: String,
    description: Option<String>,
    icon: Option<Html>,
    active: bool,
}

impl AppLink {
    pub fn new(name: impl Into<String>, url: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            url: url.into(),
            description: None,
            icon: None,
            active: false,
        }
    }

    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub fn icon(mut self, icon: Html) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn active(mut self) -> Self {
        self.active = true;
        self
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn description_text(&self) -> Option<&str> {
        self.description.as_deref()
    }

    pub fn icon_html(&self) -> Option<&Html> {
        self.icon.as_ref()
    }

    pub const fn is_active(&self) -> bool {
        self.active
    }
}

pub(super) fn render(ctx: &RenderCtx<'_>, apps: &[AppLink]) -> Option<Html> {
    let first = apps.first()?;
    let current = apps.iter().find(|app| app.active).unwrap_or(first);
    let ids = DropdownIds::new("kxed-fly-app-switcher", "fly-apps");
    let switch_label = i18n::text(ctx, "fly-apps-switch", &[]);
    let leading = current
        .icon
        .as_ref()
        .map(render_icon)
        .unwrap_or_else(|| render_initial(&current.name));
    let trigger = dropdown::trigger(
        HtmlButton::new()
            .class("kxed-fly-app-switcher-trigger")
            .aria("label", format!("{switch_label}: {}", current.name)),
        &ids,
    )
    .child(leading)
    .child(
        HtmlSpan::new()
            .class("kxed-fly-app-switcher-label")
            .child(Html::text(&current.name)),
    )
    .to_html();

    let heading_id = format!("{}-heading", ids.panel);
    let heading = HtmlP::new()
        .id(&heading_id)
        .class("kxed-fly-app-switcher-heading")
        .role("presentation")
        .child(Html::text(&i18n::text(ctx, "fly-apps-heading", &[])));

    let items = HtmlDiv::new()
        .class("kxed-fly-app-switcher-group")
        .role("group")
        .aria("labelledby", &heading_id)
        .child(heading)
        .children(apps.iter().map(render_item));

    let panel =
        dropdown::panel(HtmlDiv::new().class("kxed-fly-app-switcher-panel"), &ids).child(items);

    let assets = Assets::default().styles([
        crate::sdui::style!(file: "assets/account-menus.css"),
        crate::sdui::style!(file: "assets/app-switcher.css"),
    ]);
    Some(
        dropdown::root(HtmlDiv::new().class("kxed-fly-app-switcher"))
            .data("livecell-key", "fly-app-switcher")
            .child(trigger)
            .child(panel)
            .to_html()
            .with_assets(&assets),
    )
}

fn render_icon(icon: &Html) -> Html {
    HtmlSpan::new()
        .class("kxed-fly-app-icon")
        .aria("hidden", "true")
        .child(icon.clone())
        .to_html()
}

fn render_initial(name: &str) -> Html {
    let initial: String = name
        .chars()
        .next()
        .map(|ch| ch.to_uppercase().collect())
        .unwrap_or_default();
    HtmlSpan::new()
        .class("kxed-fly-app-badge")
        .aria("hidden", "true")
        .child(Html::text(&initial))
        .to_html()
}

fn render_item(app: &AppLink) -> Html {
    let classes = if app.active {
        "kxed-fly-app-item kxed-fly-app-current"
    } else {
        "kxed-fly-app-item"
    };
    let mut text = HtmlSpan::new().class("kxed-fly-app-meta").child(
        HtmlSpan::new()
            .class("kxed-fly-app-name")
            .child(Html::text(&app.name)),
    );
    if let Some(description) = app.description.as_deref().filter(|d| !d.is_empty()) {
        text = text.child(
            HtmlSpan::new()
                .class("kxed-fly-app-description")
                .child(Html::text(description)),
        );
    }
    let body = Html::fragment(
        app.icon
            .iter()
            .map(render_icon)
            .chain(std::iter::once(text.to_html())),
    );
    if !crate::sdui::url::is_safe_href(&app.url) {
        return HtmlSpan::new()
            .class(classes)
            .role("menuitem")
            .tabindex(-1)
            .aria("disabled", "true")
            .child(body)
            .to_html();
    }
    let mut link = HtmlA::new()
        .href(&app.url)
        .class(classes)
        .role("menuitem")
        .tabindex(-1)
        .child(body);
    if app.active {
        link = link.aria("current", "true");
    }
    link.to_html()
}
