//! 把一个 entry 渲染成 `<dl>` 里的一组：wrapper 承载 chrome 与排版，`<dt>` 是 label 与它的四个槽，`<dd>` 是值、装饰、四个内容槽、复制按钮与 helper，tooltip 是包在值外的 SDUI Tooltip。

use super::chrome::{Entry, PreparedEntry};
use super::InfolistEntry;
use crate::sdui::actions::CopyButton;
use crate::sdui::overlay::hashed_key;
use crate::sdui::schema::IconPosition;
use crate::sdui::schema::{shape, Closure, ClosureCtx, ElementKind, SchemaComponent};
use crate::sdui::{
    push_assets, push_style, render_with_assets, AttrBag, AttrBagExt, RenderSink, Tooltip,
};

/// inline 是每个 entry 一个布尔开关，与 `EntryAlign` 同理写成 inline style，不为它新增 utility class；CSS 只保留 label 堆叠在值上方这一种默认排版。
const INLINE_STYLE: &str = "display:flex;flex-wrap:wrap;align-items:baseline;column-gap:0.5rem";

pub(super) fn render_entry(
    entry: &dyn InfolistEntry,
    ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    let chrome = entry.entry();
    let prepared = PreparedEntry::new(chrome, *ctx);
    let ctx = prepared.ctx();
    if !chrome.visible.get(ctx) {
        return;
    }
    shape::leaf(ctx, shape::Leaf::Term, &chrome.column_span);
    let span = chrome.column_span.style(ctx);
    let attrs = wrapper_attributes(chrome, ctx, span.as_deref());
    let body = crate::Lazy::new(|sink: &mut RenderSink<'_>| {
        write_label(chrome, ctx, sink);
        write_value(entry, &prepared, sink);
    });
    sink.render(crate::view! {
        <div ..&attrs>{&body}</div>
    });
    push_assets(sink, &chrome.assets);
}

/// 只有取值（含图标、badge 与链接装饰），不带 label 与 `<dd>` 外壳，供表格单元格使用。
pub(super) fn entry_content(
    entry: &dyn InfolistEntry,
    ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    let chrome = entry.entry();
    let prepared = PreparedEntry::new(chrome, *ctx);
    let ctx = prepared.ctx();
    if !chrome.visible.get(ctx) {
        return;
    }
    write_decorated(chrome, ctx, |s| entry.value(&prepared, s), sink);
    if chrome.copyable.get(ctx) {
        write_copy_button(&prepared, sink);
    }
    push_assets(sink, &chrome.assets);
}

fn write_value(entry: &dyn InfolistEntry, prepared: &PreparedEntry<'_>, sink: &mut RenderSink<'_>) {
    let chrome = prepared.entry();
    let ctx = prepared.ctx();
    let slots = &chrome.slots;
    let attrs = value_attributes(chrome, ctx);
    let body = crate::Lazy::new(|sink: &mut RenderSink<'_>| {
        write_slots(
            &[
                (ElementKind::SLOT_ABOVE_CONTENT, &slots.above_content),
                (ElementKind::SLOT_BEFORE_CONTENT, &slots.before_content),
            ],
            ctx,
            sink,
        );
        write_with_tooltip(
            chrome,
            ctx,
            |s| write_decorated(chrome, ctx, |inner| entry.value(prepared, inner), s),
            sink,
        );
        write_slots(
            &[
                (ElementKind::SLOT_AFTER_CONTENT, &slots.after_content),
                (ElementKind::SLOT_BELOW_CONTENT, &slots.below_content),
            ],
            ctx,
            sink,
        );
        if chrome.copyable.get(ctx) {
            write_copy_button(prepared, sink);
        }
        write_helper(chrome, ctx, sink);
    });
    sink.render(crate::view! {
        <dd ..&attrs>{&body}</dd>
    });
}

/// 装饰顺序：图标贴着值，badge 药丸包住图标与值，链接再包住 badge；反过来会让药丸只裹住一半内容，或者在链接里再嵌一个链接。
fn write_decorated(
    entry: &Entry,
    ctx: &ClosureCtx<'_>,
    render_value: impl Fn(&mut RenderSink<'_>),
    sink: &mut RenderSink<'_>,
) {
    let safe_url = entry
        .url
        .as_ref()
        .map(|url| url.get(ctx))
        .filter(|url| !url.is_empty() && crate::sdui::url::is_safe_href(url));

    let write_inner = |sink: &mut RenderSink<'_>| {
        if entry.badge.get(ctx) {
            let (val_html, val_assets) = render_with_assets(&render_value);
            let already_badge = val_html.starts_with("<span class=\"kxed-badge");
            // 空值只出占位，不套药丸：一个灰色空药丸看起来像渲染故障，与表格列同一规则。
            let empty = val_html.is_empty()
                || val_html.starts_with("<span class=\"kxed-infolist-placeholder");
            if !already_badge && !empty {
                let class = match entry.color.as_ref().map(|color| color.get(ctx)) {
                    Some(color) => format!("kxed-badge {}", color.class()),
                    None => "kxed-badge".to_string(),
                };
                let inner = crate::Lazy::new(|s: &mut RenderSink<'_>| {
                    write_with_icon(entry, ctx, |inner| inner.buf.push_raw(&val_html), s);
                });
                sink.render(crate::view! {
                    <span class={&class} data-variant="light">{&inner}</span>
                });
                push_style(sink, crate::sdui::display::display_style());
            } else {
                write_with_icon(entry, ctx, |s| s.buf.push_raw(&val_html), sink);
            }
            sink.assets.extend_assets(&val_assets);
        } else {
            write_with_icon(entry, ctx, &render_value, sink);
        }
    };

    if let Some(url) = safe_url.as_deref() {
        let link_class = ElementKind::LINK.default_classes();
        let inner = crate::Lazy::new(write_inner);
        sink.render(crate::view! {
            <a
                class={link_class}
                data-livecell-navigate={(!entry.open_in_new_tab).then_some("")}
                href={url}
                rel={entry.open_in_new_tab.then_some("noopener noreferrer")}
                target={entry.open_in_new_tab.then_some("_blank")}
            >{&inner}</a>
        });
    } else {
        write_inner(sink);
    }
}

/// 图标是装饰而不是内容：它带 aria-hidden，屏幕阅读器读到的仍然是值本身。
fn write_with_icon(
    entry: &Entry,
    ctx: &ClosureCtx<'_>,
    render_value: impl Fn(&mut RenderSink<'_>),
    sink: &mut RenderSink<'_>,
) {
    let Some(icon) = &entry.icon else {
        render_value(sink);
        return;
    };
    let icon_html = icon.get(ctx);
    let icon_class = ElementKind::INFOLIST_ENTRY_ICON.default_classes();
    let write_icon = |s: &mut RenderSink<'_>| {
        s.render(crate::view! {
            <span class={icon_class} aria-hidden="true">{&icon_html}</span>
        });
    };
    match entry.icon_position {
        IconPosition::Before => {
            write_icon(sink);
            render_value(sink);
        }
        IconPosition::After => {
            render_value(sink);
            write_icon(sink);
        }
    }
}

fn wrapper_attributes(entry: &Entry, ctx: &ClosureCtx<'_>, span: Option<&str>) -> AttrBag {
    let mut attributes = AttrBag::new().class(ElementKind::INFOLIST_ENTRY.default_classes());
    for class in &entry.extra_classes {
        attributes = attributes.class(class.get(ctx));
    }
    if let Some(style) = wrapper_style(entry, ctx, span) {
        attributes = attributes.attr("style", style);
    }
    for (name, value) in &entry.extra_attributes {
        attributes = attributes.attr(name.get(ctx), value.get(ctx));
    }
    attributes
}

fn wrapper_style(entry: &Entry, ctx: &ClosureCtx<'_>, span: Option<&str>) -> Option<String> {
    let inline = entry.inline.get(ctx).then_some(INLINE_STYLE);
    let declarations: Vec<&str> = [inline, entry.align.style(), span]
        .into_iter()
        .flatten()
        .collect();
    (!declarations.is_empty()).then(|| declarations.join(";"))
}

/// 语义色同时写 class 与 color：class 让 badge、图标这些读 `--kxed-role` 的子元素跟着变色，inline color 让值文本自己也跟着变，取值来自 `Color` 常量因此无需过白名单。
fn value_attributes(entry: &Entry, ctx: &ClosureCtx<'_>) -> AttrBag {
    let mut attributes = AttrBag::new().class(entry.value_kind.default_classes());
    let color = entry.color.as_ref().map(|color| color.get(ctx));
    if let Some(color) = color {
        attributes = attributes.class(color.class());
    }
    let color = color.map(|color| format!("color:{}", color.text_var()));
    let text_size = super::decorate::text_size_style(entry.text_size);
    let declarations: Vec<&str> = [text_size, entry.weight.style(), color.as_deref()]
        .into_iter()
        .flatten()
        .collect();
    if !declarations.is_empty() {
        attributes = attributes.attr("style", declarations.join(";"));
    }
    attributes
}

fn write_label(entry: &Entry, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
    let slots = &entry.slots;
    // `<dl>` 要求每个 dd 都有配对的 dt，隐藏 label 因此只做视觉隐藏，不删节点。
    let base = ElementKind::INFOLIST_ENTRY_LABEL.default_classes();
    let class = if entry.hidden_label.get(ctx) {
        format!("{base} kxed-sr-only")
    } else {
        base.to_string()
    };
    let label_text = entry.label_text(ctx);
    let before = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        write_slots(
            &[
                (ElementKind::SLOT_ABOVE_LABEL, &slots.above_label),
                (ElementKind::SLOT_BEFORE_LABEL, &slots.before_label),
            ],
            ctx,
            s,
        );
    });
    let after = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        write_slots(
            &[
                (ElementKind::SLOT_AFTER_LABEL, &slots.after_label),
                (ElementKind::SLOT_BELOW_LABEL, &slots.below_label),
            ],
            ctx,
            s,
        );
    });
    sink.render(crate::view! {
        <dt class={&class}>{&before}{&label_text}{&after}</dt>
    });
}

/// tooltip 包在 `<dd>` 里的值外：`<dl>` 的分组 div 只能放 dt 与 dd，说明面板不能挂在 wrapper 上；值是链接时说明关联到链接，否则包一层补了 `tabindex` 的 span 让键盘用户也能触发。
/// id 由 entry 名、作用域与说明导出，同一段说明挂在几个 entry 上时 id 不重复。
fn write_with_tooltip(
    entry: &Entry,
    ctx: &ClosureCtx<'_>,
    render_content: impl FnOnce(&mut RenderSink<'_>),
    sink: &mut RenderSink<'_>,
) {
    let Some(text) = entry.tooltip.as_ref().map(|tooltip| tooltip.get(ctx)) else {
        render_content(sink);
        return;
    };
    if text.is_empty() {
        render_content(sink);
        return;
    }
    let (val_html, val_assets) = render_with_assets(render_content);
    let key = format!(
        "entry-{}",
        hashed_key(&format!("{}\u{0}{}\u{0}{text}", ctx.scope(), entry.name))
    );
    let tooltip = if val_html.starts_with("<a ") {
        Tooltip::raw_html(text, val_html)
    } else {
        Tooltip::raw_html(text, format!("<span>{val_html}</span>")).focusable()
    };
    tooltip
        .key(key)
        .class(ElementKind::INFOLIST_ENTRY_TOOLTIP.default_classes())
        .render_schema(ctx, sink);
    sink.assets.extend_assets(&val_assets);
}

/// helper 是值的说明而不是 entry 的独立内容，因此跟着值留在 `<dd>` 里，屏幕阅读器读完值就接着读到它。
fn write_helper(entry: &Entry, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
    let Some(helper) = entry.helper_text.as_ref().map(|h| h.get(ctx)) else {
        return;
    };
    if helper.is_empty() {
        return;
    }
    let class = ElementKind::INFOLIST_ENTRY_HELPER.default_classes();
    sink.render(crate::view! {
        <p class={class}>{&helper}</p>
    });
}

/// 复制按钮是纯客户端行为：它自带 `x-data` 作用域，因此不依赖祖先上是否已有 Alpine 组件，也不回传服务端；复制的是记录原文，不是 entry 格式化之后的展示文本。
fn write_copy_button(prepared: &PreparedEntry<'_>, sink: &mut RenderSink<'_>) {
    let text = prepared.state();
    if text.is_empty() {
        return;
    }
    let label = prepared.entry().copy_label.get(prepared.ctx());
    let target = prepared.entry().label_text(prepared.ctx());
    let aria_label = CopyButton::named(prepared.ctx(), &label, &target);
    CopyButton::make(text.as_str())
        .label(label.as_str())
        .aria_label(aria_label)
        .render_with_context(prepared.ctx(), sink);
}

/// 槽位与字段外壳同形：八个槽都是 `<div>`，行内槽的横排由 `.kxed-slot-*` 的 inline-flex 决定。
fn write_slots(
    slots: &[(ElementKind, &Option<Closure<String>>)],
    ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    for &(kind, slot) in slots {
        let Some(slot) = slot else {
            continue;
        };
        let class = kind.default_classes();
        let html = crate::PreEscaped(slot.get(ctx));
        sink.render(crate::view! {
            <div class={class}>{&html}</div>
        });
    }
}
