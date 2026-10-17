//! 列表的 DOM：外壳、选择工具条、列表项与卡片。项的顺序与 key 都来自已取回的记录，
//! `data-livecell-key` 让 morph 按记录身份复用 DOM。

use super::status::{self, ListView};
use super::{list_style, List};
use crate::action_bar::{ActionBar, ActionBarPosition, ActionBarTexts};
use crate::schema::{Closure, ClosureCtx, ElementKind, SchemaComponent, Variant};
use crate::table::{table_view_style, LoadStatus, Record};
use crate::{Color, Html, HtmlA, HtmlButton, HtmlDiv, HtmlInput, HtmlLi, HtmlUl, ToHtml};
use serde_json::json;

pub(super) fn render(list: &List, ctx: &ClosureCtx<'_>) -> Html {
    let state = &list.state;
    let view = ListView::of(state);
    let selected = if list.selectable {
        state.selected(ctx)
    } else {
        Vec::new()
    };
    let mut wrap = HtmlDiv::new()
        .class("kxed-list-wrap")
        .data("livecell-key", format!("list:{}", state.name()))
        .data("list-state", view.name());
    if list.selectable && view.shows_records() {
        // 勾选框按最近的 data-livecell-field 收集 array 形状，承载它的元素必须包住全部列表项。
        wrap = wrap.data("livecell-field", state.selected_path());
    }
    if let Some(banner) = status::banner(list, ctx, view) {
        wrap = wrap.child(banner);
    }
    if view.shows_records() {
        // 浮动条出现时顶部仍保留全选工具条，勾选不改变列表项的位置。
        let floating = list.action_bar == ActionBarPosition::Bottom;
        if list.selectable {
            let top = if floating { &[][..] } else { &selected[..] };
            wrap = wrap.child(toolbar(list, ctx, top));
        }
        wrap = wrap.child(items(list, ctx, &selected));
        if list.selectable && floating && !selected.is_empty() {
            wrap = wrap.child(toolbar(list, ctx, &selected));
        }
        if let Some(pagination) = status::pagination(list, ctx) {
            wrap = wrap.child(pagination);
        }
    }
    wrap.to_html()
        .style(table_view_style())
        .style(list_style())
        .with_assets(&list.assets)
}

fn items(list: &List, ctx: &ClosureCtx<'_>, selected: &[String]) -> Html {
    let mut element = HtmlUl::new()
        .class("kxed-list")
        .aria("label", list.label.get(ctx))
        .data("density", list.density.as_str());
    if list.is_grid() {
        element = element.class("kxed-list-grid");
        let declarations = list.grid.declarations(ctx);
        if !declarations.is_empty() {
            element = element.attr("style", declarations.join(";"));
        }
    } else if list.bordered {
        element = element.class("kxed-list-bordered");
    }
    if matches!(list.state.status(), LoadStatus::Loading) {
        element = element.aria("busy", "true");
    }
    element
        .children(
            list.state
                .records()
                .iter()
                .map(|record| item(list, ctx, record, selected)),
        )
        .to_html()
}

fn item(list: &List, ctx: &ClosureCtx<'_>, record: &Record, selected: &[String]) -> Html {
    let record_ctx = ctx.for_record(record.value());
    let rctx = &record_ctx;
    let title = list
        .title
        .as_ref()
        .map(|title| title.get(rctx))
        .unwrap_or_default();
    let mut item = HtmlLi::new()
        .class("kxed-list-item")
        .data("livecell-key", record.key());
    if list.is_grid() {
        item = item.class("kxed-list-card");
    }
    if list.selectable {
        let checked = selected.iter().any(|key| key == record.key());
        item = item.child(select_box(list, ctx, record.key(), &title, checked));
    }
    if let Some(avatar) = &list.avatar {
        item = item.child(
            HtmlDiv::new()
                .class("kxed-list-avatar")
                .child(avatar.get(rctx)),
        );
    }
    let mut main = HtmlDiv::new().class("kxed-list-main");
    if list.title.is_some() {
        main = main.child(
            HtmlDiv::new()
                .class("kxed-list-title")
                .child(title_html(list, rctx, &title)),
        );
    }
    if let Some(description) = &list.description {
        main = main.child(
            HtmlDiv::new()
                .class("kxed-list-description")
                .child(Html::text(&description.get(rctx))),
        );
    }
    if let Some(content) = &list.content {
        main = main.child(
            HtmlDiv::new()
                .class("kxed-list-content")
                .child(content.get(rctx)),
        );
    }
    item = item.child(main);
    if let Some(extra) = &list.extra {
        item = item.child(
            HtmlDiv::new()
                .class("kxed-list-extra")
                .child(extra.get(rctx)),
        );
    }
    if let Some(actions) = &list.actions {
        item = item.child(
            HtmlDiv::new()
                .class("kxed-list-actions")
                .child(actions.get(rctx).render(rctx)),
        );
    }
    item.to_html()
}

/// 标题链接与 infolist 的 url 走同一道 scheme 白名单，站内地址走 livecell 导航。
fn title_html(list: &List, ctx: &ClosureCtx<'_>, title: &str) -> Html {
    let text = Html::text(title);
    let Some(url) = list.url.as_ref().map(|url| url.get(ctx)) else {
        return text;
    };
    if url.is_empty() || !crate::url::is_safe_href(&url) {
        return text;
    }
    HtmlA::new()
        .class(ElementKind::LINK.default_classes())
        .href(url)
        .data("livecell-navigate", "")
        .child(text)
        .to_html()
}

/// 勾选框的可访问名称带上项标题，读屏用户听到的是「选择 Alice」而不是一串同名的「选择」。
fn select_box(list: &List, ctx: &ClosureCtx<'_>, key: &str, title: &str, checked: bool) -> Html {
    let prefix = list.texts.select_item.get(ctx);
    let label = if title.is_empty() {
        prefix
    } else {
        format!("{prefix} {title}")
    };
    let mut control = HtmlInput::new()
        .class(ElementKind::CHECKBOX.default_classes())
        .class("kxed-list-select")
        .r#type("checkbox")
        .value(key)
        .aria("label", label)
        .data("livecell-model", list.state.selected_target())
        .data("livecell-value", "array")
        .data("livecell-events", "change");
    if checked {
        control = control.checked();
    }
    control.to_html()
}

/// 全选直接写入这一次渲染的全部 key；服务端读取时再与当时的记录求交集，
/// 渲染之后记录变了，多出来的 key 不会作用到任何记录上。选中非空时整条换成 `ActionBar`。
fn toolbar(list: &List, ctx: &ClosureCtx<'_>, selected: &[String]) -> Html {
    let keys: Vec<&str> = list.state.records().iter().map(Record::key).collect();
    if !selected.is_empty() {
        let count = format!("{} {}", selected.len(), list.texts.selected_count.get(ctx));
        let texts = ActionBarTexts {
            label: Closure::value(list.action_bar_label.get(ctx)),
            selected: Closure::value(count),
            clear: Closure::value(list.texts.clear_selection.get(ctx)),
            select_all: Closure::value(list.texts.select_all.get(ctx)),
        };
        return ActionBar::make(list.state.selected_target(), selected.to_vec())
            .select_all(json!(keys), keys.len())
            .position(list.action_bar)
            .texts(texts)
            .with_actions(list.bulk_actions.clone())
            .render_schema(ctx);
    }
    let mut button = HtmlButton::new()
        .class(ElementKind::BUTTON.default_classes())
        .class(Color::Default.class())
        .data("kxed-size", "sm")
        .r#type("button")
        .data("livecell-update", list.state.selected_target())
        .data("livecell-update-value", json!(keys).to_string())
        .child(Html::text(&list.texts.select_all.get(ctx)));
    if let Some(variant) = Variant::Ghost.class() {
        button = button.class(variant);
    }
    if keys.is_empty() {
        button = button.disabled();
    }
    HtmlDiv::new()
        .class("kxed-list-toolbar")
        .child(button)
        .to_html()
}
