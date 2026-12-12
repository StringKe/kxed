//! 列表的 DOM：外壳、选择工具条、列表项与卡片。项的顺序与 key 都来自已取回的记录，`data-livecell-key` 让 morph 按记录身份复用 DOM。

use super::status::{self, ListView};
use super::{list_style, List};
use crate::sdui::action_bar::{ActionBar, ActionBarPosition, ActionBarTexts};
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, SchemaComponent, Variant};
use crate::sdui::table::{table_view_style, LoadStatus, Record};
use crate::sdui::{push_assets, push_style, Color, RenderSink};
use serde_json::json;

pub(super) fn render(list: &List, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
    let state = &list.state;
    let view = ListView::of(state);
    let selected = if list.selectable {
        state.selected(ctx)
    } else {
        Vec::new()
    };
    sink.buf
        .push_static("<div class=\"kxed-list-wrap\" data-livecell-key=\"list:");
    sink.buf.push_attr_escaped(state.name());
    sink.buf.push_static("\" data-list-state=\"");
    sink.buf.push_static(view.name());
    sink.buf.push_static("\"");
    if list.selectable && view.shows_records() {
        sink.buf.push_static(" data-livecell-field=\"");
        sink.buf.push_attr_escaped(&state.selected_path());
        sink.buf.push_static("\"");
    }
    sink.buf.push_static(">");
    status::render_banner(list, ctx, view, sink);
    if view.shows_records() {
        let floating = list.action_bar == ActionBarPosition::Bottom;
        if list.selectable {
            let top = if floating { &[][..] } else { &selected[..] };
            render_toolbar(list, ctx, top, sink);
        }
        render_items(list, ctx, &selected, sink);
        if list.selectable && floating && !selected.is_empty() {
            render_toolbar(list, ctx, &selected, sink);
        }
        status::render_pagination(list, ctx, sink);
    }
    sink.buf.push_static("</div>");
    push_style(sink, table_view_style());
    push_style(sink, list_style());
    push_assets(sink, &list.assets);
}

fn render_items(
    list: &List,
    ctx: &ClosureCtx<'_>,
    selected: &[String],
    sink: &mut RenderSink<'_>,
) {
    sink.buf.push_static("<ul class=\"kxed-list");
    if list.is_grid() {
        sink.buf.push_static(" kxed-list-grid");
    } else if list.bordered {
        sink.buf.push_static(" kxed-list-bordered");
    }
    sink.buf.push_static("\" aria-label=\"");
    sink.buf.push_attr_escaped(&list.label.get(ctx));
    sink.buf.push_static("\" data-density=\"");
    sink.buf.push_static(list.density.as_str());
    sink.buf.push_static("\"");
    if list.is_grid() {
        let declarations = list.grid.declarations(ctx);
        if !declarations.is_empty() {
            sink.buf.push_static(" style=\"");
            sink.buf.push_attr_escaped(&declarations.join(";"));
            sink.buf.push_static("\"");
        }
    }
    if matches!(list.state.status(), LoadStatus::Loading) {
        sink.buf.push_static(" aria-busy=\"true\"");
    }
    sink.buf.push_static(">");
    for record in list.state.records() {
        render_item(list, ctx, record, selected, sink);
    }
    sink.buf.push_static("</ul>");
}

fn render_item(
    list: &List,
    ctx: &ClosureCtx<'_>,
    record: &Record,
    selected: &[String],
    sink: &mut RenderSink<'_>,
) {
    let record_ctx = ctx.for_record(record.value());
    let rctx = &record_ctx;
    let title = list
        .title
        .as_ref()
        .map(|title| title.get(rctx))
        .unwrap_or_default();
    sink.buf.push_static("<li class=\"kxed-list-item");
    if list.is_grid() {
        sink.buf.push_static(" kxed-list-card");
    }
    sink.buf.push_static("\" data-livecell-key=\"");
    sink.buf.push_attr_escaped(record.key());
    sink.buf.push_static("\">");
    if list.selectable {
        let checked = selected.iter().any(|key| key == record.key());
        render_select_box(list, ctx, record.key(), &title, checked, sink);
    }
    if let Some(avatar) = &list.avatar {
        sink.buf.push_static("<div class=\"kxed-list-avatar\">");
        avatar.render(rctx, sink);
        sink.buf.push_static("</div>");
    }
    sink.buf.push_static("<div class=\"kxed-list-main\">");
    if list.title.is_some() {
        sink.buf.push_static("<div class=\"kxed-list-title\">");
        render_title(list, rctx, &title, sink);
        sink.buf.push_static("</div>");
    }
    if let Some(description) = &list.description {
        sink.buf
            .push_static("<div class=\"kxed-list-description\">");
        sink.buf.push_escaped(&description.get(rctx));
        sink.buf.push_static("</div>");
    }
    if let Some(content) = &list.content {
        sink.buf.push_static("<div class=\"kxed-list-content\">");
        content.render(rctx, sink);
        sink.buf.push_static("</div>");
    }
    sink.buf.push_static("</div>");
    if let Some(extra) = &list.extra {
        sink.buf.push_static("<div class=\"kxed-list-extra\">");
        extra.render(rctx, sink);
        sink.buf.push_static("</div>");
    }
    if let Some(actions) = &list.actions {
        sink.buf.push_static("<div class=\"kxed-list-actions\">");
        actions.get(rctx).render(rctx, sink);
        sink.buf.push_static("</div>");
    }
    sink.buf.push_static("</li>");
}

/// 标题链接与 infolist 的 url 走同一道 scheme 白名单，站内地址走 livecell 导航。
fn render_title(list: &List, ctx: &ClosureCtx<'_>, title: &str, sink: &mut RenderSink<'_>) {
    let Some(url) = list.url.as_ref().map(|url| url.get(ctx)) else {
        sink.buf.push_escaped(title);
        return;
    };
    if url.is_empty() || !crate::sdui::url::is_safe_href(&url) {
        sink.buf.push_escaped(title);
        return;
    }
    sink.buf.push_static("<a class=\"");
    sink.buf
        .push_attr_escaped(ElementKind::LINK.default_classes());
    sink.buf.push_static("\" href=\"");
    sink.buf.push_attr_escaped(&url);
    sink.buf.push_static("\" data-livecell-navigate=\"\">");
    sink.buf.push_escaped(title);
    sink.buf.push_static("</a>");
}

/// 勾选框的可访问名称带上项标题，读屏用户听到的是「选择 Alice」而不是一串同名的「选择」。
fn render_select_box(
    list: &List,
    ctx: &ClosureCtx<'_>,
    key: &str,
    title: &str,
    checked: bool,
    sink: &mut RenderSink<'_>,
) {
    let prefix = list.texts.select_item.get(ctx);
    let label = if title.is_empty() {
        prefix
    } else {
        format!("{prefix} {title}")
    };
    sink.buf.push_static("<input class=\"");
    sink.buf
        .push_attr_escaped(ElementKind::CHECKBOX.default_classes());
    sink.buf
        .push_static(" kxed-list-select\" type=\"checkbox\" value=\"");
    sink.buf.push_attr_escaped(key);
    sink.buf.push_static("\" aria-label=\"");
    sink.buf.push_attr_escaped(&label);
    sink.buf.push_static("\" data-livecell-model=\"");
    sink.buf.push_attr_escaped(&list.state.selected_target());
    sink.buf
        .push_static("\" data-livecell-value=\"array\" data-livecell-events=\"change\"");
    if checked {
        sink.buf.push_static(" checked");
    }
    sink.buf.push_static(">");
}

/// 全选直接写入这一次渲染的全部 key；服务端读取时再与当时的记录求交集，渲染之后记录变了，多出来的 key 不会作用到任何记录上。选中非空时整条换成 `ActionBar`。
fn render_toolbar(
    list: &List,
    ctx: &ClosureCtx<'_>,
    selected: &[String],
    sink: &mut RenderSink<'_>,
) {
    let keys: Vec<&str> = list.state.records().iter().map(Record::key).collect();
    if !selected.is_empty() {
        let texts = ActionBarTexts {
            label: Closure::value(list.action_bar_label.get(ctx)),
            selected: list.texts.selected_count.clone(),
            clear: Closure::value(list.texts.clear_selection.get(ctx)),
            select_all: Closure::value(list.texts.select_all.get(ctx)),
        };
        ActionBar::make(list.state.selected_target(), selected.to_vec())
            .select_all(json!(keys), keys.len())
            .position(list.action_bar)
            .texts(texts)
            .with_actions(list.bulk_actions.clone())
            .render_schema(ctx, sink);
        return;
    }
    sink.buf
        .push_static("<div class=\"kxed-list-toolbar\"><button class=\"");
    sink.buf
        .push_attr_escaped(ElementKind::BUTTON.default_classes());
    sink.buf.push_static(" ");
    sink.buf.push_attr_escaped(Color::Default.class());
    if let Some(variant) = Variant::Ghost.class() {
        sink.buf.push_static(" ");
        sink.buf.push_attr_escaped(variant);
    }
    sink.buf
        .push_static("\" data-kxed-size=\"sm\" type=\"button\" data-livecell-update=\"");
    sink.buf.push_attr_escaped(&list.state.selected_target());
    sink.buf.push_static("\" data-livecell-update-value=\"");
    sink.buf.push_attr_escaped(&json!(keys).to_string());
    sink.buf.push_static("\"");
    if keys.is_empty() {
        sink.buf.push_static(" disabled");
    }
    sink.buf.push_static(">");
    sink.buf.push_escaped(&list.texts.select_all.get(ctx));
    sink.buf.push_static("</button></div>");
}
