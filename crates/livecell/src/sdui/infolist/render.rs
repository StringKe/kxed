//! 把一个 entry 渲染成 `<dl>` 里的一组：wrapper 承载 chrome 与排版，`<dt>` 是 label、tooltip、hint 与它的四个槽，`<dd>` 是值、装饰、四个内容槽、复制按钮与 helper。

use super::InfolistEntry;
use super::chrome::{Entry, PreparedEntry};
use super::row_link::write_row_title;
use crate::sdui::actions::CopyButton;
use crate::sdui::overlay::{hashed_key, help_mark};
use crate::sdui::schema::IconPosition;
use crate::sdui::schema::{ClosureCtx, ElementKind, SchemaComponent, shape};
use crate::sdui::{
    AttrBag, AttrBagExt, RecordLink, RenderSink, push_assets, push_style, render_with_assets,
};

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

/// 只有取值（含图标、badge 与链接装饰），不带 label 与 `<dd>` 外壳，供表格单元格使用；`title` 是主列那一格的整行链接与行号。
pub(super) fn entry_content(
    entry: &dyn InfolistEntry,
    ctx: &ClosureCtx<'_>,
    title: Option<(&RecordLink, usize)>,
    sink: &mut RenderSink<'_>,
) {
    let chrome = entry.entry();
    let prepared = PreparedEntry::new(chrome, *ctx);
    let ctx = prepared.ctx();
    if !chrome.visible.get(ctx) {
        return;
    }
    let value = |s: &mut RenderSink<'_>| {
        write_decorated(
            chrome,
            ctx,
            |inner: &mut RenderSink<'_>| entry.value(&prepared, inner),
            s,
        );
    };
    match title {
        Some((link, number)) => write_row_title(link, number, ctx, value, sink),
        None => value(sink),
    }
    if !entry.has_own_copy_button() && chrome.copyable.get(ctx) {
        write_copy_button(&prepared, sink);
    }
    push_assets(sink, &chrome.assets);
}

fn write_value(entry: &dyn InfolistEntry, prepared: &PreparedEntry<'_>, sink: &mut RenderSink<'_>) {
    let chrome = prepared.entry();
    let ctx = prepared.ctx();
    let slots = &chrome.slots;
    let attrs = value_attributes(chrome, ctx);
    let has_copy =
        !entry.has_own_copy_button() && chrome.copyable.get(ctx) && !prepared.state().is_empty();
    let has_value_row = slots.before_content.is_some() || slots.after_content.is_some() || has_copy;
    let body = crate::Lazy::new(|sink: &mut RenderSink<'_>| {
        write_slot(
            ElementKind::SLOT_ABOVE_CONTENT,
            &slots.above_content,
            ctx,
            sink,
        );
        if has_value_row {
            let row = crate::Lazy::new(|s: &mut RenderSink<'_>| {
                write_slot(
                    ElementKind::SLOT_BEFORE_CONTENT,
                    &slots.before_content,
                    ctx,
                    s,
                );
                write_decorated(chrome, ctx, |inner| entry.value(prepared, inner), s);
                if has_copy {
                    write_copy_button(prepared, s);
                }
                write_slot(
                    ElementKind::SLOT_AFTER_CONTENT,
                    &slots.after_content,
                    ctx,
                    s,
                );
            });
            sink.render(crate::view! {
                <div class="kxed-infolist-entry-value-row">{&row}</div>
            });
        } else {
            write_decorated(chrome, ctx, |inner| entry.value(prepared, inner), sink);
        }
        write_slot(
            ElementKind::SLOT_BELOW_CONTENT,
            &slots.below_content,
            ctx,
            sink,
        );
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
    // 按取值决定有没有图标的条目返回空串，不留空壳。
    if icon_html.0.is_empty() {
        render_value(sink);
        return;
    }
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
    if entry.inline.get(ctx) {
        attributes = attributes.class("kxed-infolist-entry-inline");
    }
    for class in &entry.extra_classes {
        attributes = attributes.class(class.get(ctx));
    }
    if let Some(style) = wrapper_style(entry, span) {
        attributes = attributes.attr("style", style);
    }
    for (name, value) in &entry.extra_attributes {
        attributes = attributes.extra(name.get(ctx), value.get(ctx));
    }
    attributes
}

fn wrapper_style(entry: &Entry, span: Option<&str>) -> Option<String> {
    let declarations: Vec<&str> = [entry.align.style(), span].into_iter().flatten().collect();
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
    let base = ElementKind::INFOLIST_ENTRY_LABEL.default_classes();
    let hidden = entry.hidden_label.get(ctx);
    let label_text = entry.label_text(ctx);
    let non_empty = |c: &Option<crate::sdui::schema::Closure<String>>| {
        c.as_ref().map(|v| v.get(ctx)).filter(|t| !t.is_empty())
    };
    let (tooltip, hint) = (non_empty(&entry.tooltip), non_empty(&entry.hint));
    let has_extras = tooltip.is_some()
        || hint.is_some()
        || slots.above_label.is_some()
        || slots.before_label.is_some()
        || slots.after_label.is_some()
        || slots.below_label.is_some();
    if !has_extras {
        let class = if hidden {
            format!("{base} kxed-sr-only")
        } else {
            base.to_string()
        };
        sink.render(crate::view! { <dt class={&class}>{&label_text}</dt> });
        return;
    }
    let (label_text, tooltip, hint) = (label_text.as_str(), tooltip.as_deref(), hint.as_deref());
    let body = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        write_slot(ElementKind::SLOT_ABOVE_LABEL, &slots.above_label, ctx, s);
        let row = crate::Lazy::new(|rs: &mut RenderSink<'_>| {
            write_slot(ElementKind::SLOT_BEFORE_LABEL, &slots.before_label, ctx, rs);
            if hidden {
                rs.render(crate::view! { <span class="kxed-sr-only">{label_text}</span> });
            } else {
                rs.buf.push_escaped(label_text);
            }
            if let Some(text) = tooltip {
                let key = format!(
                    "entry-{}",
                    hashed_key(&format!("{}\u{0}{}\u{0}{text}", ctx.scope(), entry.name))
                );
                help_mark(text.to_owned(), key, ctx)
                    .class(ElementKind::INFOLIST_ENTRY_TOOLTIP.default_classes())
                    .render_schema(ctx, rs);
            }
            write_slot(ElementKind::SLOT_AFTER_LABEL, &slots.after_label, ctx, rs);
            if let Some(hint) = hint {
                let hint_class = format!(
                    "{} kxed-infolist-entry-hint",
                    ElementKind::HINT.default_classes()
                );
                rs.render(crate::view! { <span class={&hint_class}>{hint}</span> });
            }
        });
        s.render(crate::view! { <div class="kxed-infolist-entry-label-row">{&row}</div> });
        write_slot(ElementKind::SLOT_BELOW_LABEL, &slots.below_label, ctx, s);
    });
    sink.render(crate::view! { <dt class={base}>{&body}</dt> });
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

/// 复制按钮是纯客户端行为：点击由 document 上的委托处理，不依赖祖先组件，也不回传服务端；复制的是记录原文，不是 entry 格式化之后的展示文本。
pub(crate) fn write_copy_button(prepared: &PreparedEntry<'_>, sink: &mut RenderSink<'_>) {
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

fn write_slot(
    kind: ElementKind,
    slot: &Option<crate::sdui::SchemaSlot>,
    ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    crate::sdui::schema::render_wrapped_slot(kind.default_classes(), slot, ctx, sink);
}
