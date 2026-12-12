//! Drawer 的 HTML。开合由 runtime 的 `kxedDrawer` 组件从 field store 读取：隐藏 input 承载 store 值，组件与服务端 morph 都改它，所以浏览器与服务端对开合只有一个来源，批次发出后到响应回来之前也不会回弹。

use super::{drawer_field, Drawer};
use crate::hooks::{HookPayload, OverlayHook};
use crate::sdui::overlay::{drawer_style, state_key};
use crate::sdui::schema::{ClosureCtx, Color};
use crate::sdui::{
    push_assets, push_style, write_el, write_void_el, AttrBag, AttrBagExt, Button, HtmlBuffer,
    Lazy, RenderSink,
};
use serde_json::json;

const PANEL_REF: &str = "kxedDrawerPanel";
const TRIGGER_REF: &str = "kxedDrawerTrigger";
const STATE_REF: &str = "kxedDrawerState";
const CLOSE_ICON_SVG: &str = "<span class=\"kxed-close-icon\" aria-hidden=\"true\"><svg viewBox=\"0 0 24 24\" width=\"16\" height=\"16\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><path d=\"M18 6 6 18\"/><path d=\"m6 6 12 12\"/></svg></span>";

/// 遮罩淡入、面板从所在边滑入，两者在 drawer.css 里按根上的阶段 class 取起止态。
const TRANSITION: [(&str, &str); 4] = [
    ("x-transition:enter", "kxed-drawer-enter"),
    ("x-transition:enter-start", "kxed-drawer-hidden"),
    ("x-transition:leave", "kxed-drawer-leave"),
    ("x-transition:leave-end", "kxed-drawer-hidden"),
];

pub(super) fn render(drawer: &Drawer, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
    let key = state_key(&drawer.key.get(ctx), "drawer");
    let path = drawer_field(&key);
    let open = drawer.is_open(ctx);
    let ids = Ids::new(&key);
    let options = json!({"path": path, "open": open, "live": drawer.live});
    // kxedSync 在开合转变时搬移焦点：打开聚焦面板，关闭还给来源或触发按钮。
    let mut scope_attrs = AttrBag::new()
        .class("kxed-drawer-scope")
        .data("livecell-key", format!("drawer:{key}"))
        .attr("x-data", format!("kxedDrawer({options})"))
        .attr("x-effect", "kxedSync()");
    if let Some(action) = &drawer.close_after {
        let action = serde_json::to_string(&action.get(ctx)).expect("action name serializes");
        scope_attrs = scope_attrs.attr(
            "x-on:kxed:message-completed.dot.window",
            format!("kxedCompleted($event, {action})"),
        );
    }
    let tooltip_key = format!("{}-tooltip", ids.panel);

    let write_drawer = |sink: &mut RenderSink<'_>| {
        let mut body_buf = HtmlBuffer::new();
        {
            let mut body_sink = RenderSink::new(&mut body_buf, sink.assets);
            drawer.schema.get(ctx).render(ctx, &mut body_sink);
        }
        let body_html = body_buf.into_string();
        let backdrop_close = drawer.resolve_backdrop_close(ctx, &body_html);
        let backdrop_token = if backdrop_close { "true" } else { "false" };
        let mut root_attrs = AttrBag::new()
            .class("kxed-drawer")
            .data("placement", drawer.placement.token())
            .data("kxed-backdrop-close", backdrop_token)
            .attr("x-show", "kxedOpen()");
        if let Some(size) = drawer.size.get(ctx).data_value() {
            root_attrs = root_attrs.data(crate::sdui::OverlaySize::DATA, size);
        }
        for (name, value) in TRANSITION {
            root_attrs = root_attrs.attr(name, value);
        }
        if !open {
            root_attrs = root_attrs.attr("x-cloak", "");
        }

        write_el(sink, "div", &scope_attrs, |sink| {
            write_state_input(&path, open, drawer.live, sink);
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
                trigger.render_control(ctx, sink);
            }
            write_el(sink, "div", &root_attrs, |sink| {
                if drawer.modal {
                    let mut backdrop_attrs = AttrBag::new()
                        .class("kxed-drawer-backdrop")
                        .data("kxed-backdrop-close", backdrop_token);
                    if backdrop_close {
                        backdrop_attrs = backdrop_attrs.attr("x-on:click", "kxedSet(false)");
                    }
                    write_el(sink, "div", &backdrop_attrs, |_| {});
                }
                write_panel(drawer, ctx, &key, &ids, &body_html, sink);
            });
        });
        push_style(sink, drawer_style());
        push_assets(sink, &drawer.assets);
    };

    match &drawer.trigger {
        Some(chrome) => chrome.wrap_dropdown_tooltip(ctx, &tooltip_key, Lazy(write_drawer), sink),
        None => write_drawer(sink),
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
fn write_state_input(path: &str, open: bool, live: bool, sink: &mut RenderSink<'_>) {
    let marker = format!("field:{path}");
    let mut attrs = AttrBag::new()
        .attr("type", "hidden")
        .attr("value", if open { "true" } else { "false" })
        .attr("x-ref", STATE_REF);
    if live {
        attrs = attrs
            .data("livecell-model", marker)
            .data("livecell-debounce", "0");
    } else {
        attrs = attrs.data("livecell-restore", marker);
    }
    write_void_el(sink.buf, "input", &attrs);
}

fn write_panel(
    drawer: &Drawer,
    ctx: &ClosureCtx<'_>,
    key: &str,
    ids: &Ids,
    body_html: &str,
    sink: &mut RenderSink<'_>,
) {
    let description = drawer
        .description
        .as_ref()
        .map(|description| description.get(ctx));
    let mut panel_attrs = AttrBag::new()
        .id(&ids.panel)
        .class("kxed-drawer-panel")
        .role("dialog")
        .aria("labelledby", &ids.heading)
        .tabindex(-1)
        .attr("x-ref", PANEL_REF);
    if drawer.modal {
        panel_attrs = panel_attrs
            .aria("modal", "true")
            .attr("x-on:keydown.tab", "kxedTrap($event)");
    }
    if drawer.close_on_escape.get(ctx) {
        panel_attrs = panel_attrs.attr("x-on:keydown.escape", "kxedEscape($event)");
    }
    if description.is_some() {
        panel_attrs = panel_attrs.aria("describedby", &ids.description);
    }

    write_el(sink, "section", &panel_attrs, |sink| {
        write_header(drawer, ctx, ids, sink);
        if let Some(description) = &description {
            let desc_attrs = AttrBag::new()
                .id(&ids.description)
                .class("kxed-drawer-description");
            write_el(sink, "p", &desc_attrs, |sink| {
                sink.buf.push_escaped(description);
            });
        }
        let payload = HookPayload::Overlay {
            id: Some(key),
            kind: "drawer",
        };
        let body_attrs = AttrBag::new().class("kxed-drawer-body");
        write_el(sink, "div", &body_attrs, |sink| {
            if let Some(rc) = ctx.render_ctx() {
                rc.render_hook_to(OverlayHook::DrawerBodyBefore, payload, sink);
            }
            sink.buf.push_raw(body_html);
            if let Some(rc) = ctx.render_ctx() {
                rc.render_hook_to(OverlayHook::DrawerBodyAfter, payload, sink);
            }
        });
        if let Some(footer) = &drawer.footer {
            let footer_attrs = AttrBag::new().class("kxed-drawer-footer");
            write_el(sink, "footer", &footer_attrs, |sink| {
                footer.get(ctx).render(ctx, sink);
            });
        }
    });
}

fn write_header(drawer: &Drawer, ctx: &ClosureCtx<'_>, ids: &Ids, sink: &mut RenderSink<'_>) {
    let header_attrs = AttrBag::new().class("kxed-drawer-header");
    write_el(sink, "header", &header_attrs, |sink| {
        let heading_attrs = AttrBag::new()
            .id(&ids.heading)
            .class("kxed-drawer-heading");
        write_el(sink, "h2", &heading_attrs, |sink| {
            sink.buf.push_escaped(&drawer.heading.get(ctx));
        });
        if drawer.closable {
            let close_attrs = AttrBag::new()
                .attr("type", "button")
                .class("kxed-drawer-close kxed-close-button")
                .class(Color::Default.class())
                .aria("label", drawer.close_label.get(ctx))
                .attr("x-on:click", "kxedSet(false)");
            write_el(sink, "button", &close_attrs, |sink| {
                sink.buf.push_static(CLOSE_ICON_SVG);
            });
        }
    });
}
