//! 把一个 entry 渲染成 `<dl>` 里的一组：wrapper 承载 chrome 与排版，`<dt>` 是 label 与它的四个槽，`<dd>` 是值、装饰、四个内容槽、复制按钮与 helper，tooltip 是包在值外的 SDUI Tooltip。

use super::chrome::{Entry, PreparedEntry};
use super::InfolistEntry;
use crate::sdui::overlay::hashed_key;
use crate::sdui::schema::IconPosition;
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, SchemaComponent};
use crate::sdui::{
    Html, HtmlA, HtmlAttributes, HtmlButton, HtmlDd, HtmlDiv, HtmlDt, HtmlP, HtmlSpan, ToHtml,
    Tooltip,
};

/// inline 是每个 entry 一个布尔开关，与 `EntryAlign` 同理写成 inline style，不为它新增 utility class；CSS 只保留 label 堆叠在值上方这一种默认排版。
const INLINE_STYLE: &str = "display:flex;flex-wrap:wrap;align-items:baseline;column-gap:0.5rem";

pub(super) fn render_entry(entry: &dyn InfolistEntry, ctx: &ClosureCtx<'_>) -> Html {
    let chrome = entry.entry();
    let prepared = PreparedEntry::new(chrome, *ctx);
    let ctx = prepared.ctx();
    if !chrome.visible.get(ctx) {
        return Html::default();
    }
    let span = chrome.column_span.style(ctx);
    HtmlDiv::new()
        .with_attributes(wrapper_attributes(chrome, ctx, span.as_deref()))
        .child(label_html(chrome, ctx))
        .child(value_html(entry, &prepared))
        .to_html()
        .with_assets(&chrome.assets)
}

/// 只有取值（含图标、badge 与链接装饰），不带 label 与 `<dd>` 外壳，供表格单元格使用。
pub(super) fn entry_content(entry: &dyn InfolistEntry, ctx: &ClosureCtx<'_>) -> Html {
    let chrome = entry.entry();
    let prepared = PreparedEntry::new(chrome, *ctx);
    let ctx = prepared.ctx();
    if !chrome.visible.get(ctx) {
        return Html::default();
    }
    decorated(chrome, ctx, entry.value(&prepared)).with_assets(&chrome.assets)
}

fn value_html(entry: &dyn InfolistEntry, prepared: &PreparedEntry<'_>) -> Html {
    let chrome = prepared.entry();
    let ctx = prepared.ctx();
    let slots = &chrome.slots;
    let mut children = Vec::new();
    push_slot(
        &mut children,
        ElementKind::SLOT_ABOVE_CONTENT,
        &slots.above_content,
        ctx,
    );
    push_slot(
        &mut children,
        ElementKind::SLOT_BEFORE_CONTENT,
        &slots.before_content,
        ctx,
    );
    children.push(wrap_tooltip(
        chrome,
        ctx,
        decorated(chrome, ctx, entry.value(prepared)),
    ));
    push_slot(
        &mut children,
        ElementKind::SLOT_AFTER_CONTENT,
        &slots.after_content,
        ctx,
    );
    push_slot(
        &mut children,
        ElementKind::SLOT_BELOW_CONTENT,
        &slots.below_content,
        ctx,
    );
    if chrome.copyable.get(ctx) {
        children.extend(copy_button(prepared));
    }
    children.extend(helper_html(chrome, ctx));
    HtmlDd::new()
        .with_attributes(value_attributes(chrome, ctx))
        .children(children)
        .to_html()
}

/// 装饰顺序：图标贴着值，badge 药丸包住图标与值，链接再包住 badge；反过来会让药丸只裹住一半内容，或者在链接里再嵌一个链接。
fn decorated(entry: &Entry, ctx: &ClosureCtx<'_>, value: Html) -> Html {
    let already_badge = value.__rendered().starts_with("<span class=\"kxed-badge");
    let mut content = attach_icon(entry, ctx, value);
    if entry.badge.get(ctx) && !already_badge {
        let mut badge = HtmlSpan::new()
            .class("kxed-badge")
            .data("variant", "light");
        if let Some(color) = entry.color.as_ref().map(|color| color.get(ctx)) {
            badge = badge.class(color.class());
        }
        content = badge
            .child(content)
            .to_html()
            .style(crate::sdui::display::display_style());
    }
    linked(entry, ctx, content)
}

/// 图标是装饰而不是内容：它带 aria-hidden，屏幕阅读器读到的仍然是值本身。
fn attach_icon(entry: &Entry, ctx: &ClosureCtx<'_>, value: Html) -> Html {
    let Some(icon) = &entry.icon else {
        return value;
    };
    let icon = HtmlSpan::new()
        .class(ElementKind::INFOLIST_ENTRY_ICON.default_classes())
        .aria("hidden", "true")
        .child(icon.get(ctx))
        .to_html();
    match entry.icon_position {
        IconPosition::Before => Html::fragment([icon, value]),
        IconPosition::After => Html::fragment([value, icon]),
    }
}

/// href 与 Redirect 走同一道 scheme 白名单，被拒的地址不渲染链接而是原样交回内容。
fn linked(entry: &Entry, ctx: &ClosureCtx<'_>, content: Html) -> Html {
    let Some(url) = &entry.url else {
        return content;
    };
    let url = url.get(ctx);
    if url.is_empty() || !crate::sdui::url::is_safe_href(&url) {
        return content;
    }
    let mut link = HtmlA::new()
        .class(ElementKind::LINK.default_classes())
        .href(url)
        .child(content);
    if entry.open_in_new_tab {
        link = link.target("_blank").rel("noopener noreferrer");
    } else {
        link = link.data("livecell-navigate", "");
    }
    link.to_html()
}

fn wrapper_attributes(entry: &Entry, ctx: &ClosureCtx<'_>, span: Option<&str>) -> HtmlAttributes {
    let mut attributes = HtmlAttributes::new().class(ElementKind::INFOLIST_ENTRY.default_classes());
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
fn value_attributes(entry: &Entry, ctx: &ClosureCtx<'_>) -> HtmlAttributes {
    let mut attributes = HtmlAttributes::new().class(entry.value_kind.default_classes());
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

fn label_html(entry: &Entry, ctx: &ClosureCtx<'_>) -> Html {
    let slots = &entry.slots;
    let mut children = Vec::new();
    push_slot(
        &mut children,
        ElementKind::SLOT_ABOVE_LABEL,
        &slots.above_label,
        ctx,
    );
    push_slot(
        &mut children,
        ElementKind::SLOT_BEFORE_LABEL,
        &slots.before_label,
        ctx,
    );
    children.push(Html::text(&entry.label_text(ctx)));
    push_slot(
        &mut children,
        ElementKind::SLOT_AFTER_LABEL,
        &slots.after_label,
        ctx,
    );
    push_slot(
        &mut children,
        ElementKind::SLOT_BELOW_LABEL,
        &slots.below_label,
        ctx,
    );
    let mut label = HtmlDt::new().class(ElementKind::INFOLIST_ENTRY_LABEL.default_classes());
    if entry.hidden_label.get(ctx) {
        // `<dl>` 要求每个 dd 都有配对的 dt，隐藏 label 因此只做视觉隐藏，不删节点。
        label = label.class("kxed-sr-only");
    }
    label.children(children).to_html()
}

/// tooltip 包在 `<dd>` 里的值外：`<dl>` 的分组 div 只能放 dt 与 dd，说明面板不能挂在 wrapper 上；值是链接时说明关联到链接，否则包一层补了 `tabindex` 的 span 让键盘用户也能触发。
/// id 由 entry 名、作用域与说明导出，同一段说明挂在几个 entry 上时 id 不重复。
fn wrap_tooltip(entry: &Entry, ctx: &ClosureCtx<'_>, value: Html) -> Html {
    let Some(text) = entry.tooltip.as_ref().map(|tooltip| tooltip.get(ctx)) else {
        return value;
    };
    if text.is_empty() {
        return value;
    }
    let key = format!(
        "entry-{}",
        hashed_key(&format!("{}\u{0}{}\u{0}{text}", ctx.scope(), entry.name))
    );
    let tooltip = if value.__rendered().starts_with("<a ") {
        Tooltip::html(text, value)
    } else {
        Tooltip::html(text, HtmlSpan::new().child(value).to_html()).focusable()
    };
    tooltip
        .key(key)
        .class(ElementKind::INFOLIST_ENTRY_TOOLTIP.default_classes())
        .render_schema(ctx)
}

/// helper 是值的说明而不是 entry 的独立内容，因此跟着值留在 `<dd>` 里，屏幕阅读器读完值就接着读到它。
fn helper_html(entry: &Entry, ctx: &ClosureCtx<'_>) -> Option<Html> {
    let helper = entry.helper_text.as_ref()?.get(ctx);
    (!helper.is_empty()).then(|| {
        HtmlP::new()
            .class(ElementKind::INFOLIST_ENTRY_HELPER.default_classes())
            .child(Html::text(&helper))
            .to_html()
    })
}

/// 复制按钮是纯客户端行为：它自带 `x-data` 作用域，因此不依赖祖先上是否已有 Alpine 组件，也不回传服务端；复制的是记录原文，不是 entry 格式化之后的展示文本。
fn copy_button(prepared: &PreparedEntry<'_>) -> Option<Html> {
    let text = prepared.state();
    if text.is_empty() {
        return None;
    }
    let label = prepared.entry().copy_label.get(prepared.ctx());
    Some(
        HtmlButton::new()
            .r#type("button")
            .class(ElementKind::INFOLIST_COPY.default_classes())
            .data("livecell-copy", text)
            .child(Html::text(&label))
            .to_html(),
    )
}

/// 槽位与字段外壳同形：八个槽都是 `<div>`，行内槽的横排由 `.kxed-slot-*` 的 inline-flex 决定。
fn push_slot(
    children: &mut Vec<Html>,
    kind: ElementKind,
    slot: &Option<Closure<Html>>,
    ctx: &ClosureCtx<'_>,
) {
    let Some(slot) = slot else {
        return;
    };
    children.push(
        HtmlDiv::new()
            .class(kind.default_classes())
            .child(slot.get(ctx))
            .to_html(),
    );
}
