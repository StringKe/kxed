//! Drawer 的 HTML。开合从 `$get` 读取：隐藏 input 承载 store 值，`$set` 与服务端 morph
//! 都改它，所以浏览器与服务端对开合只有一个来源，批次发出后到响应回来之前也不会回弹。

use super::{drawer_field, Drawer};
use crate::overlay::{focus_trap, overlay_style, owns_event, state_key};
use crate::schema::{ClosureCtx, Color};
use crate::{
    Button, Html, HtmlButton, HtmlDiv, HtmlFooter, HtmlH2, HtmlHeader, HtmlInput, HtmlP,
    HtmlSection, ToHtml,
};

const PANEL_REF: &str = "kxedDrawerPanel";
const TRIGGER_REF: &str = "kxedDrawerTrigger";
const STATE_REF: &str = "kxedDrawerState";

/// 开合转变时搬移焦点：打开时记下来源并聚焦面板，关闭时还给来源，来源已被 morph 摘掉时还给触发按钮。
/// `kxedShown` 以服务端开合初始化，页面载入与 morph 都不会被当成一次打开而抢走焦点。
const FOCUS_EFFECT: &str = "const now=kxedOpen(); if (now !== kxedShown) { kxedShown=now; if (now) { kxedReturn=document.activeElement; $nextTick(() => $refs.kxedDrawerPanel?.focus()) } else { const back=kxedReturn?.isConnected ? kxedReturn : $refs.kxedDrawerTrigger; kxedReturn=null; back?.focus() } }";

pub(super) fn render(drawer: &Drawer, context: &ClosureCtx<'_>) -> Html {
    let key = state_key(&drawer.key.get(context), "drawer");
    let path = drawer_field(&key);
    let open = drawer.is_open(context);
    let ids = Ids::new(&key);
    let mut scope = HtmlDiv::new()
        .class("kxed-drawer-scope")
        .data("livecell-key", format!("drawer:{key}"))
        .attr("x-data", state(&path, open, drawer.live))
        .attr("x-effect", FOCUS_EFFECT)
        .child(state_input(&path, open, drawer.live));
    if let Some(action) = &drawer.close_after {
        let action = serde_json::to_string(&action.get(context)).expect("action name serializes");
        scope = scope.attr("x-on:kxed:message-completed.dot.window", format!("if (kxedOpen() && $event.detail.target === {action} && $event.detail.valid) kxedSet(false)"));
    }
    if let Some(chrome) = &drawer.trigger {
        let trigger = Button::from_chrome(chrome.clone())
            .alpine("x-ref", TRIGGER_REF)
            .alpine("x-on:click", "kxedSet(true)")
            .alpine("x-bind:aria-expanded", "kxedOpen() ? 'true' : 'false'")
            .extra_attribute("aria-haspopup", "dialog")
            .extra_attribute("aria-controls", ids.panel.clone());
        scope = scope.child(trigger.render_with_context(context));
    }
    let mut root = HtmlDiv::new()
        .class("kxed-drawer")
        .data("placement", drawer.placement.token())
        .data("size", drawer.size.token())
        .attr("x-show", "kxedOpen()");
    if !open {
        root = root.attr("x-cloak", "");
    }
    if drawer.modal {
        let backdrop = HtmlDiv::new().class("kxed-drawer-backdrop");
        root = root.child(if drawer.close_on_backdrop {
            backdrop.attr("x-on:click", "kxedSet(false)")
        } else {
            backdrop
        });
    }
    root = root.child(panel(drawer, context, &ids));
    scope
        .child(root)
        .to_html()
        .style(overlay_style())
        .with_assets(&drawer.assets)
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

/// Alpine 作用域。path 已经规整成只含字母、数字、`-`、`_` 与 `$.` 的串，可以直接放进单引号字面量。
fn state(path: &str, open: bool, live: bool) -> String {
    let notify = if live {
        format!("; $refs.{STATE_REF}.dispatchEvent(new Event('input', {{ bubbles: true }}))")
    } else {
        String::new()
    };
    format!("{{kxedShown:{open}, kxedReturn:null, kxedOpen() {{ const value=$get('{path}'); return value === true || value === 'true' }}, kxedSet(value) {{ $set('{path}', value){notify} }}}}")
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

fn panel(drawer: &Drawer, context: &ClosureCtx<'_>, ids: &Ids) -> Html {
    let description = drawer
        .description
        .as_ref()
        .map(|description| description.get(context));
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
            .attr("x-on:keydown.tab", focus_trap(PANEL_REF));
    }
    if drawer.close_on_escape {
        panel = panel.attr(
            "x-on:keydown.escape",
            format!(
                "if ({}) {{ $event.stopPropagation(); kxedSet(false) }}",
                owns_event(PANEL_REF)
            ),
        );
    }
    if description.is_some() {
        panel = panel.aria("describedby", &ids.description);
    }
    panel = panel.child(header(drawer, context, ids));
    if let Some(description) = description {
        panel = panel.child(
            HtmlP::new()
                .id(&ids.description)
                .class("kxed-drawer-description")
                .child(Html::text(&description)),
        );
    }
    panel = panel.child(
        HtmlDiv::new()
            .class("kxed-drawer-body")
            .child(drawer.schema.get(context).render(context)),
    );
    if let Some(footer) = &drawer.footer {
        panel = panel.child(
            HtmlFooter::new()
                .class("kxed-drawer-footer")
                .child(footer.get(context).render(context)),
        );
    }
    panel.to_html()
}

fn header(drawer: &Drawer, context: &ClosureCtx<'_>, ids: &Ids) -> Html {
    let mut header = HtmlHeader::new().class("kxed-drawer-header").child(
        HtmlH2::new()
            .id(&ids.heading)
            .class("kxed-drawer-heading")
            .child(Html::text(&drawer.heading.get(context))),
    );
    if drawer.closable {
        header = header.child(
            HtmlButton::new()
                .r#type("button")
                .class("kxed-drawer-close")
                .class(Color::Default.class())
                .aria("label", drawer.close_label.get(context))
                .attr("x-on:click", "kxedSet(false)")
                .child(Html::text("\u{d7}")),
        );
    }
    header.to_html()
}
