//! Drawer 的 HTML。开合由 runtime 的 `kxedDrawer` 组件从 field store 读取：隐藏 input 承载 store 值，组件与服务端 morph 都改它，所以浏览器与服务端对开合只有一个来源，批次发出后到响应回来之前也不会回弹。

use super::{drawer_field, Drawer};
use crate::hooks::{HookPayload, OverlayHook};
use crate::sdui::overlay::{drawer_style, state_key};
use crate::sdui::schema::{ClosureCtx, Color};
use crate::sdui::{
    Button, Html, HtmlButton, HtmlDiv, HtmlFooter, HtmlH2, HtmlHeader, HtmlInput, HtmlP,
    HtmlSection, ToHtml,
};
use serde_json::json;

const PANEL_REF: &str = "kxedDrawerPanel";
const TRIGGER_REF: &str = "kxedDrawerTrigger";
const STATE_REF: &str = "kxedDrawerState";

/// 遮罩淡入、面板从所在边滑入，两者在 drawer.css 里按根上的阶段 class 取起止态。
const TRANSITION: [(&str, &str); 4] = [
    ("x-transition:enter", "kxed-drawer-enter"),
    ("x-transition:enter-start", "kxed-drawer-hidden"),
    ("x-transition:leave", "kxed-drawer-leave"),
    ("x-transition:leave-end", "kxed-drawer-hidden"),
];

pub(super) fn render(drawer: &Drawer, ctx: &ClosureCtx<'_>) -> Html {
    let key = state_key(&drawer.key.get(ctx), "drawer");
    let path = drawer_field(&key);
    let open = drawer.is_open(ctx);
    let ids = Ids::new(&key);
    let options = json!({"path": path, "open": open, "live": drawer.live});
    // kxedSync 在开合转变时搬移焦点：打开聚焦面板，关闭还给来源或触发按钮。
    let mut scope = HtmlDiv::new()
        .class("kxed-drawer-scope")
        .data("livecell-key", format!("drawer:{key}"))
        .attr("x-data", format!("kxedDrawer({options})"))
        .attr("x-effect", "kxedSync()")
        .child(state_input(&path, open, drawer.live));
    if let Some(action) = &drawer.close_after {
        let action = serde_json::to_string(&action.get(ctx)).expect("action name serializes");
        scope = scope.attr(
            "x-on:kxed:message-completed.dot.window",
            format!("kxedCompleted($event, {action})"),
        );
    }
    let tooltip_key = format!("{}-tooltip", ids.panel);
    if let Some(chrome) = &drawer.trigger {
        let mut trigger = Button::from_chrome(chrome.clone())
            .alpine("x-ref", TRIGGER_REF)
            .alpine("x-on:click", "kxedSet(true)")
            .alpine("x-bind:aria-expanded", "kxedOpen() ? 'true' : 'false'")
            .extra_attribute("aria-haspopup", "dialog")
            .extra_attribute("aria-controls", ids.panel.clone());
        if let Some(id) = chrome.dropdown_tooltip_id(ctx, &tooltip_key) {
            trigger = trigger.extra_attribute("aria-describedby", id);
        }
        scope = scope.child(trigger.render_control(ctx));
    }
    let body_html = drawer.schema.get(ctx).render(ctx);
    let backdrop_close = drawer.resolve_backdrop_close(ctx, body_html.rendered());
    let backdrop_token = if backdrop_close { "true" } else { "false" };
    let mut root = HtmlDiv::new()
        .class("kxed-drawer")
        .data("placement", drawer.placement.token())
        .data("kxed-backdrop-close", backdrop_token)
        .attr("x-show", "kxedOpen()");
    if let Some(size) = drawer.size.get(ctx).data_value() {
        root = root.data(crate::sdui::OverlaySize::DATA, size);
    }
    for (name, value) in TRANSITION {
        root = root.attr(name, value);
    }
    if !open {
        root = root.attr("x-cloak", "");
    }
    if drawer.modal {
        let backdrop = HtmlDiv::new()
            .class("kxed-drawer-backdrop")
            .data("kxed-backdrop-close", backdrop_token);
        root = root.child(if backdrop_close {
            backdrop.attr("x-on:click", "kxedSet(false)")
        } else {
            backdrop
        });
    }
    root = root.child(panel(drawer, ctx, &key, &ids, body_html));
    let html = scope
        .child(root)
        .to_html()
        .style(drawer_style())
        .with_assets(&drawer.assets);
    match &drawer.trigger {
        Some(chrome) => chrome.wrap_dropdown_tooltip(ctx, &tooltip_key, html),
        None => html,
    }
}

struct Ids {
    panel: String,
    heading: String,
    description: String,
}

impl Ids {
    fn new(key: &str) -> Self {
        Self {
            panel: format!("kxed-drawer-{key}"),
            heading: format!("kxed-drawer-{key}-heading"),
            description: format!("kxed-drawer-{key}-description"),
        }
    }
}

/// 承载开合的隐藏 input。live 时带 model 绑定，`input` 事件让 runtime 立即回传这次开合。
fn state_input(path: &str, open: bool, live: bool) -> Html {
    let marker = format!("field:{path}");
    let input = HtmlInput::new()
        .r#type("hidden")
        .value(if open { "true" } else { "false" })
        .attr("x-ref", STATE_REF);
    if live {
        return input
            .data("livecell-model", marker)
            .data("livecell-debounce", "0")
            .to_html();
    }
    input.data("livecell-restore", marker).to_html()
}

fn panel(drawer: &Drawer, ctx: &ClosureCtx<'_>, key: &str, ids: &Ids, body_html: Html) -> Html {
    let description = drawer
        .description
        .as_ref()
        .map(|description| description.get(ctx));
    let mut panel = HtmlSection::new()
        .id(&ids.panel)
        .class("kxed-drawer-panel")
        .role("dialog")
        .aria("labelledby", &ids.heading)
        .tabindex(-1)
        .attr("x-ref", PANEL_REF);
    if drawer.modal {
        panel = panel
            .aria("modal", "true")
            .attr("x-on:keydown.tab", "kxedTrap($event)");
    }
    if drawer.close_on_escape.get(ctx) {
        panel = panel.attr("x-on:keydown.escape", "kxedEscape($event)");
    }
    if description.is_some() {
        panel = panel.aria("describedby", &ids.description);
    }
    panel = panel.child(header(drawer, ctx, ids));
    if let Some(description) = description {
        panel = panel.child(
            HtmlP::new()
                .id(&ids.description)
                .class("kxed-drawer-description")
                .child(Html::text(&description)),
        );
    }
    let payload = HookPayload::Overlay {
        id: Some(key),
        kind: "drawer",
    };
    let mut body_div = HtmlDiv::new().class("kxed-drawer-body");
    if let Some(before) = ctx
        .render_ctx()
        .and_then(|rc| rc.render_hook_html(OverlayHook::DrawerBodyBefore, payload))
    {
        body_div = body_div.child(before);
    }
    body_div = body_div.child(body_html);
    if let Some(after) = ctx
        .render_ctx()
        .and_then(|rc| rc.render_hook_html(OverlayHook::DrawerBodyAfter, payload))
    {
        body_div = body_div.child(after);
    }
    panel = panel.child(body_div);
    if let Some(footer) = &drawer.footer {
        panel = panel.child(
            HtmlFooter::new()
                .class("kxed-drawer-footer")
                .child(footer.get(ctx).render(ctx)),
        );
    }
    panel.to_html()
}

fn header(drawer: &Drawer, ctx: &ClosureCtx<'_>, ids: &Ids) -> Html {
    let mut header = HtmlHeader::new().class("kxed-drawer-header").child(
        HtmlH2::new()
            .id(&ids.heading)
            .class("kxed-drawer-heading")
            .child(Html::text(&drawer.heading.get(ctx))),
    );
    if drawer.closable {
        header = header.child(
            HtmlButton::new()
                .r#type("button")
                .class("kxed-drawer-close kxed-close-button")
                .class(Color::Default.class())
                .aria("label", drawer.close_label.get(ctx))
                .attr("x-on:click", "kxedSet(false)")
                .child(crate::sdui::close_icon()),
        );
    }
    header.to_html()
}
