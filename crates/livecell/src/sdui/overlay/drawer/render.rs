//! Drawer 的 HTML。开合由 runtime 的 `kxedDrawer` 组件从 field store 读取：隐藏 input 承载 store 值，组件与服务端 morph 都改它，所以浏览器与服务端对开合只有一个来源，批次发出后到响应回来之前也不会回弹。

use super::Drawer;
use crate::hooks::{HookPayload, OverlayHook};
use crate::sdui::overlay::{drawer_style, state_key};
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::{
    AttrBag, AttrBagExt, Button, HtmlBuffer, Lazy, PreEscaped, RenderSink, RenderSsr, push_assets,
    push_style,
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

pub(super) fn render(drawer: &Drawer, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
    crate::sdui::bundles::push_sdui_components(sink);
    crate::sdui::bundles::push_ui_extras(sink);
    let key = state_key(&drawer.key.get(ctx), "drawer");
    let path = drawer.resolve_state_path(ctx);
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
        let columns;
        {
            let mut body_sink = RenderSink::new(&mut body_buf, sink.assets);
            let body_ctx = ctx.without_position();
            let schema = drawer.schema.get(&body_ctx);
            columns = schema.columns_style();
            schema.render(&body_ctx, &mut body_sink);
        }
        let body_html = body_buf.into_string();
        let backdrop_close = drawer.resolve_backdrop_close(ctx, &body_html);
        let backdrop_token = if backdrop_close { "true" } else { "false" };
        // 打开后 `.kxed-drawer` 整体移进 body 末端的 Portal，找不到页面根；动作批次与客户端校验靠它自带的作用域收集抽屉里的字段。
        let mut root_attrs = AttrBag::new()
            .class("kxed-drawer")
            .data("livecell-validate-scope", "")
            .data("placement", drawer.placement.token())
            .data("kxed-backdrop-close", backdrop_token)
            .attr("x-show", "kxedOpen()");
        root_attrs = mark_open(root_attrs, open);
        if let Some(size) = drawer.size.get(ctx).data_value() {
            root_attrs = root_attrs.data(crate::sdui::OverlaySize::DATA, size);
        }
        for (name, value) in TRANSITION {
            root_attrs = root_attrs.attr(name, value);
        }
        if !open {
            root_attrs = root_attrs.attr("x-cloak", "");
        }

        let scope_body = Lazy::new(|sink: &mut RenderSink<'_>| {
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
                sink.render(trigger.control(ctx));
            }
            let backdrop_click = backdrop_close.then_some("kxedSet(false)");
            let panel = Lazy::new(|sink: &mut RenderSink<'_>| {
                write_panel(
                    drawer,
                    &ctx.without_position(),
                    &key,
                    &ids,
                    (&body_html, columns.as_deref()),
                    sink,
                );
            });
            let root_attrs_ref = &root_attrs;
            crate::view! {
                <div ..root_attrs_ref>
                    @if drawer.modal {
                        <div
                            class="kxed-drawer-backdrop"
                            data-kxed-backdrop-close={backdrop_token}
                            x-on:click=backdrop_click
                        ></div>
                    }
                    {panel}
                </div>
            }
            .render_to(sink);
        });
        let scope_attrs_ref = &scope_attrs;
        crate::view! {
            <div ..scope_attrs_ref>{scope_body}</div>
        }
        .render_to(sink);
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

/// 抽屉与筛选面板的打开标记，actions.css 按它锁定背景滚动。服务端记着打开时直接输出，Alpine 启动前也锁着。
pub(crate) fn mark_open(attrs: AttrBag, open: bool) -> AttrBag {
    let attrs = attrs.attr("x-bind:data-kxed-open", "kxedOpen()");
    if open {
        attrs.data("kxed-open", "true")
    } else {
        attrs
    }
}

/// 承载开合的隐藏 input。live 时带 model 绑定，`input` 事件让 runtime 立即回传这次开合。
pub(crate) fn write_state_input(path: &str, open: bool, live: bool, sink: &mut RenderSink<'_>) {
    let marker = format!("field:{path}");
    let value = if open { "true" } else { "false" };
    let model = live.then_some(marker.as_str());
    let debounce = live.then_some("0");
    let restore = (!live).then_some(marker.as_str());
    crate::view! {
        <input
            type="hidden"
            value={value}
            x-ref={STATE_REF}
            data-livecell-model=model
            data-livecell-debounce=debounce
            data-livecell-restore=restore
        >
    }
    .render_to(sink);
}

fn write_panel(
    drawer: &Drawer,
    ctx: &ClosureCtx<'_>,
    key: &str,
    ids: &Ids,
    (body_html, columns): (&str, Option<&str>),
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
        panel_attrs = panel_attrs.attr("x-on:keydown.escape.window", "kxedEscape($event)");
    } else {
        panel_attrs = panel_attrs.data("kxed-escape-close", "false");
    }
    if description.is_some() {
        panel_attrs = panel_attrs.aria("describedby", &ids.description);
    }

    let body_key = drawer.body_key.as_deref();
    let payload = HookPayload::Overlay {
        id: Some(key),
        kind: "drawer",
    };
    let header_view = Lazy::new(|sink: &mut RenderSink<'_>| {
        write_header(drawer, ctx, ids, sink);
    });
    let body_content = Lazy::new(|sink: &mut RenderSink<'_>| {
        if let Some(rc) = ctx.render_ctx() {
            rc.render_hook_to(OverlayHook::DrawerBodyBefore, payload, sink);
        }
        sink.buf.push_raw(body_html);
        if let Some(rc) = ctx.render_ctx() {
            rc.render_hook_to(OverlayHook::DrawerBodyAfter, payload, sink);
        }
    });
    let footer_view = drawer.footer.as_ref().map(|footer| {
        Lazy::new(|sink: &mut RenderSink<'_>| {
            footer.render(ctx, sink);
        })
    });

    crate::view! {
        <section ..panel_attrs>
            {header_view}
            @if let Some(ref error) = drawer.error {
                <p class="kxed-modal-error" role="alert">{error}</p>
            }
            @if let Some(ref description) = description {
                <p id={ids.description.as_str()} class="kxed-drawer-description">{description}</p>
            }
            <div class="kxed-drawer-body" style=columns data-livecell-key=body_key>{body_content}</div>
            @if let Some(ref footer_view) = footer_view {
                <footer class="kxed-drawer-footer">{footer_view}</footer>
            }
        </section>
    }
    .render_to(sink);
}

fn write_header(drawer: &Drawer, ctx: &ClosureCtx<'_>, ids: &Ids, sink: &mut RenderSink<'_>) {
    let heading = drawer.heading.get(ctx);
    let icon = drawer.icon.as_ref().map(|icon| icon.get(ctx));
    let close_label = drawer.closable.then(|| drawer.close_label.get(ctx));
    let header_actions = drawer.header_actions.as_ref().map(|slot| {
        Lazy::new(|s: &mut RenderSink<'_>| {
            slot.render_non_empty(ctx, s, |html, inner| {
                crate::view! {
                    <div class="kxed-drawer-header-actions">{crate::PreEscaped(html)}</div>
                }
                .render_to(inner);
            });
        })
    });
    crate::view! {
        <header class="kxed-drawer-header">
            @if let Some(ref icon) = icon {
                <span class={ElementKind::BUTTON_SECTION.default_classes()} aria-hidden="true">
                    {PreEscaped(icon.0.as_str())}
                </span>
            }
            <h2 id={ids.heading.as_str()} class="kxed-drawer-heading">{heading}</h2>
            @if let Some(ref actions) = header_actions {
                {actions}
            }
            @if let Some(ref label) = close_label {
                {crate::sdui::close_button(
                    label.as_str(),
                    crate::sdui::Size::Md,
                    crate::sdui::CloseVariant::Subtle,
                    crate::sdui::AttrBag::new()
                        .class("kxed-drawer-close")
                        .attr("x-on:click", "kxedSet(false)"),
                )}
            }
        </header>
    }
    .render_to(sink);
}
