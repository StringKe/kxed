//! 列表的 DOM：外壳、选择工具条、列表项与卡片。项的顺序与 key 都来自已取回的记录，`data-livecell-key` 让 morph 按记录身份复用 DOM。

use super::status::{self, ListView};
use super::{List, list_style};
use crate::sdui::action_bar::{ActionBar, ActionBarTexts};
use crate::sdui::schema::{
    Closure, ClosureCtx, ElementKind, SchemaComponent, SchemaComponentExt, Variant,
};
use crate::sdui::table::{LoadStatus, Record};
use crate::sdui::{Color, Lazy, RenderSink, RenderSsr, push_assets, push_style, view};
use serde_json::json;

pub(super) fn render(list: &List, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
    if crate::sdui::schema::nested::collecting(ctx) {
        if let Some(source) = &list.bulk_actions {
            source.get(ctx).render(ctx, sink);
        }
        return;
    }
    let state = &list.state;
    let view = ListView::of(state);
    let selected = if list.selectable {
        state.selected(ctx)
    } else {
        Vec::new()
    };
    let selected = selected.as_slice();
    let livecell_key = format!("list:{}", state.name());
    let state_name = view.name();
    let livecell_field = (list.selectable && view.shows_records()).then(|| state.selected_path());
    let shows_records = view.shows_records();
    let floating = list.action_bar.is_floating();
    if list.selectable {
        // 批量操作条的 Escape 与离场在这个脚本里，要在第一次勾选前就装上。
        crate::sdui::bundles::push_ui_extras(sink);
    }
    view! {
        <div
            class="kxed-list-wrap"
            data-livecell-key={&livecell_key}
            data-list-state={state_name}
            data-livecell-field={livecell_field.as_deref()}
        >
            {Lazy::new(|s| status::render_banner(list, ctx, view, s))}
            @if shows_records {
                {Lazy::new(|s| {
                    if list.selectable {
                        let complete = !selected.is_empty()
                            && list.state.records().iter().all(|r| selected.iter().any(|k| k == r.key()));
                        if floating && complete {
                            // 浮动模式全选完只留占位，列表项不跳动，也不再给无效的全选键。
                            view! { <div class="kxed-list-toolbar"></div> }.render_to(s);
                        } else {
                            let top = if floating { &[][..] } else { selected };
                            render_toolbar(list, ctx, top, s);
                        }
                    }
                    render_items(list, ctx, selected, s);
                    if list.selectable && floating && !selected.is_empty() {
                        render_toolbar(list, ctx, selected, s);
                    }
                    status::render_pagination(list, ctx, s);
                })}
            }
        </div>
    }
    .render_to(sink);
    push_style(sink, list_style());
    push_assets(sink, &list.assets);
}

fn render_items(list: &List, ctx: &ClosureCtx<'_>, selected: &[String], sink: &mut RenderSink<'_>) {
    let ul_class = if list.is_grid() {
        "kxed-list kxed-list-grid"
    } else if list.bordered {
        "kxed-list kxed-list-bordered"
    } else {
        "kxed-list"
    };
    let aria_label = list.label.get(ctx);
    let density = list.density.as_str();
    let style = list
        .is_grid()
        .then(|| {
            let declarations = list.grid.declarations(ctx);
            (!declarations.is_empty()).then(|| declarations.join(";"))
        })
        .flatten();
    let aria_busy = matches!(list.state.status(), LoadStatus::Loading).then_some("true");
    view! {
        <ul
            class={ul_class}
            aria-label={&aria_label}
            data-density={density}
            style={style.as_deref()}
            aria-busy={aria_busy}
        >
            {Lazy::new(|s| {
                for record in list.state.records() {
                    render_item(list, ctx, record, selected, s);
                }
            })}
        </ul>
    }
    .render_to(sink);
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
    let item_class = if list.is_grid() {
        "kxed-list-item kxed-list-card"
    } else {
        "kxed-list-item"
    };
    let key = record.key();
    let title_ref = title.as_str();
    let description = list.description.as_ref().map(|d| d.get(rctx));
    let description_ref = description.as_deref();
    view! {
        <li class={item_class} data-livecell-key={key}>
            {Lazy::new(|s| {
                if list.selectable {
                    let checked = selected.iter().any(|k| k == key);
                    render_select_box(list, ctx, key, title_ref, checked, s);
                }
            })}
            @if let Some(avatar) = &list.avatar {
                <div class="kxed-list-avatar">
                    {avatar.view_in(rctx)}
                </div>
            }
            <div class="kxed-list-main">
                @if list.title.is_some() {
                    <div class="kxed-list-title">
                        {Lazy::new(|s| render_title(list, rctx, title_ref, s))}
                    </div>
                }
                @if let Some(description) = description_ref {
                    <div class="kxed-list-description">{description}</div>
                }
                @if let Some(content) = &list.content {
                    <div class="kxed-list-content">
                        {content.view_in(rctx)}
                    </div>
                }
            </div>
            @if let Some(extra) = &list.extra {
                <div class="kxed-list-extra">
                    {extra.view_in(rctx)}
                </div>
            }
            @if let Some(actions) = &list.actions {
                <div class="kxed-list-actions">
                    {actions.view_in(rctx)}
                </div>
            }
        </li>
    }
    .render_to(sink);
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
    let link_class = ElementKind::LINK.default_classes();
    view! {
        <a class={link_class} href={&url} data-livecell-navigate="">{title}</a>
    }
    .render_to(sink);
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
    let input_class = format!(
        "{} kxed-list-select",
        ElementKind::CHECKBOX.default_classes()
    );
    let model = list.state.selected_target();
    view! {
        <input
            class={&input_class}
            type="checkbox"
            value={key}
            aria-label={&label}
            data-livecell-model={&model}
            data-livecell-value="array"
            data-livecell-events="change"
            checked={checked}
        >
    }
    .render_to(sink);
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
            .without_close_button_if(list.action_bar_without_close_button.get(ctx))
            .close_on_escape_if(list.action_bar_close_on_escape.get(ctx))
            .texts(texts)
            .with_actions(list.bulk_actions.clone())
            .render_schema(ctx, sink);
        return;
    }
    let btn_class = format!(
        "{} {} {}",
        ElementKind::BUTTON.default_classes(),
        Color::Gray.class(),
        Variant::Subtle.class()
    );
    let target = list.state.selected_target();
    let update_value = json!(keys).to_string();
    let disabled = keys.is_empty();
    let select_all_label = list.texts.select_all.get(ctx);
    view! {
        <div class="kxed-list-toolbar">
            <button
                class={&btn_class}
                data-kxed-size="sm"
                type="button"
                data-livecell-update={&target}
                data-livecell-update-value={&update_value}
                disabled={disabled}
            >
                {&select_all_label}
            </button>
        </div>
    }
    .render_to(sink);
}
