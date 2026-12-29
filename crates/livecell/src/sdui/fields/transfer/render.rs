//! Transfer 的 HTML。勾选状态只在浏览器里：插件据 `data-kxed-transfer-*` 标记维护全选半选、计数与移动按钮的可用性，点击移动时读根节点上的 `data-kxed-value` 算出新数组。

use super::Transfer;
use super::items::render_list;
use super::source::Resolved;
use crate::sdui::fields::choice::required_note;
use crate::sdui::fields::pin_input::carrier::without_attrs;
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind};
use crate::sdui::{
    AttrBag, AttrBagExt, Lazy, PreEscaped, PreparedField, RenderSink, RenderSsr, view,
};
use serde_json::Value;

const PANEL: ElementKind = ElementKind::new("kxed-transfer-panel");
const HEADER: ElementKind = ElementKind::new("kxed-transfer-header");
const ACTIONS: ElementKind = ElementKind::new("kxed-transfer-actions");
const COUNT: ElementKind = ElementKind::new("kxed-transfer-count");

pub(super) struct Labels {
    pub load_more: Closure<String>,
    pub empty: Closure<String>,
}

impl Default for Labels {
    fn default() -> Self {
        Self {
            load_more: crate::sdui::i18n::msg("sdui-load-more"),
            empty: crate::sdui::i18n::msg("sdui-no-data"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Side {
    Source,
    Target,
}

impl Side {
    pub(super) fn token(self) -> &'static str {
        match self {
            Self::Source => "source",
            Self::Target => "target",
        }
    }
}

struct Panel<'a> {
    side: Side,
    title: String,
    items: &'a [Resolved],
    interactive: bool,
    ctx: &'a ClosureCtx<'a>,
}

pub(super) fn render(
    transfer: &Transfer,
    prepared: &PreparedField<'_>,
    values: &[String],
    sink: &mut RenderSink<'_>,
) {
    crate::sdui::bundles::push_form_widgets(sink);
    let ctx = prepared.ctx();
    let name = prepared.name.as_str();
    let target = ctx.item_path(name);
    let interactive = transfer.field.is_interactive(&ctx);
    let one_way = transfer.one_way.get(&ctx);
    let search =
        crate::sdui::fields::autocomplete::listbox::store_text(&ctx, &format!("{name}:search"));
    let (source_items, has_more) = source_page(transfer, &ctx, values, &search);
    let target_items = target_items(transfer, &ctx, values);
    let titles = [transfer.titles[0].get(&ctx), transfer.titles[1].get(&ctx)];
    let value_json = serde_json::to_string(values).expect("transfer value serializes");
    let mut control = without_attrs(
        &prepared.control_attributes(),
        &["required", "disabled", "readonly", "placeholder"],
    )
    .id(name)
    .role("group")
    .data("kxed-value", value_json);
    if interactive {
        control = control.data("livecell-transfer", &target);
    }
    let (control, required_hint) = required_note(prepared, control);
    let remove_label = |label: &str| ctx.sdui_with("sdui-remove-item", &[("item", label.into())]);
    let removal = (one_way && interactive).then_some((target.as_str(), values));
    let move_to = |title: &str| ctx.sdui_with("sdui-transfer-move-to", &[("title", title.into())]);

    let titles_ref = &titles;
    let target_ref = target.as_str();
    let search_ref = search.as_str();
    let source_items_ref = &source_items;
    let target_items_ref = &target_items;
    let remove_label_ref = &remove_label;
    let move_to_ref = &move_to;
    let ctx_ref = &ctx;

    sink.render(view! {
        <div ..control>
            {Lazy::new(|s| {
                render_panel(
                    name,
                    Panel {
                        side: Side::Source,
                        title: titles_ref[0].clone(),
                        items: source_items_ref,
                        interactive,
                        ctx: ctx_ref,
                    },
                    s,
                    Lazy::new(|s| {
                        if transfer.searchable.get(ctx_ref) {
                            render_search_input(
                                transfer,
                                ctx_ref,
                                target_ref,
                                search_ref,
                                &titles_ref[0],
                                s,
                            );
                        }
                        render_list(
                            name,
                            Side::Source,
                            source_items_ref,
                            interactive,
                            None,
                            remove_label_ref,
                            s,
                        );
                        if source_items_ref.is_empty() {
                            render_empty(&transfer.labels.empty.get(ctx_ref), s);
                        }
                        if has_more {
                            render_load_more(
                                &transfer.labels.load_more.get(ctx_ref),
                                target_ref,
                                search_ref,
                                s,
                            );
                        }
                    }),
                );
            })}
            <div class={ACTIONS.default_classes()}>
                {Lazy::new(|s| render_move_button(Side::Target, &move_to_ref(&titles_ref[1]), interactive, s))}
                @if !one_way {
                    {Lazy::new(|s| render_move_button(Side::Source, &move_to_ref(&titles_ref[0]), interactive, s))}
                }
            </div>
            {Lazy::new(|s| {
                render_panel(
                    name,
                    Panel {
                        side: Side::Target,
                        title: titles_ref[1].clone(),
                        items: target_items_ref,
                        interactive: interactive && !one_way,
                        ctx: ctx_ref,
                    },
                    s,
                    Lazy::new(|s| {
                        render_list(
                            name,
                            Side::Target,
                            target_items_ref,
                            interactive,
                            removal,
                            remove_label_ref,
                            s,
                        );
                        if target_items_ref.is_empty() {
                            render_empty(&transfer.labels.empty.get(ctx_ref), s);
                        }
                    }),
                );
            })}
        </div>
        {PreEscaped(required_hint.as_str())}
    });
}

/// 静态数据源在服务端过滤与分页；远程数据源由应用给出当前页，这里只去掉已在目标栏里的项。
fn source_page(
    transfer: &Transfer,
    ctx: &ClosureCtx<'_>,
    values: &[String],
    search: &str,
) -> (Vec<Resolved>, bool) {
    let outside = |item: &Resolved| !values.contains(&item.key);
    if transfer.source.is_remote() {
        let items = transfer
            .source
            .page(ctx)
            .into_iter()
            .filter(outside)
            .collect();
        let has_more = transfer
            .has_more
            .as_ref()
            .is_some_and(|has_more| has_more.get(ctx));
        return (items, has_more);
    }
    let needle = search.to_lowercase();
    let matched: Vec<Resolved> = transfer
        .source
        .statics(ctx)
        .into_iter()
        .filter(outside)
        .filter(|item| item.label.to_lowercase().contains(&needle))
        .collect();
    let page = ctx
        .get(&format!("{}:page", ctx.name()))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let shown = usize::try_from(page)
        .unwrap_or(usize::MAX)
        .saturating_add(1)
        .saturating_mul(transfer.page_size.get(ctx).max(1));
    let has_more = matched.len() > shown;
    (matched.into_iter().take(shown).collect(), has_more)
}

/// 目标栏按字段值的顺序排列；找不到展示信息的 id 仍然列出，校验会把它标成错误。
fn target_items(transfer: &Transfer, ctx: &ClosureCtx<'_>, values: &[String]) -> Vec<Resolved> {
    let known = transfer.source.known(ctx);
    values
        .iter()
        .map(|id| {
            known
                .iter()
                .find(|item| &item.key == id)
                .cloned()
                .unwrap_or_else(|| Resolved {
                    key: id.clone(),
                    label: id.clone(),
                    description: None,
                    disabled: false,
                })
        })
        .collect()
}

fn render_panel(name: &str, panel: Panel<'_>, sink: &mut RenderSink<'_>, body: impl RenderSsr) {
    let side = panel.side.token();
    let title_id = format!("{name}-{side}-title");
    let selectable = panel.items.iter().filter(|item| !item.disabled).count();
    let count_str = panel.items.len().to_string();
    let select_all_label = panel.interactive.then(|| {
        panel.ctx.sdui_with(
            "sdui-transfer-select-all",
            &[("title", panel.title.as_str().into())],
        )
    });
    sink.render(view! {
        <section
            class={PANEL.default_classes()}
            data-kxed-side={side}
            aria-labelledby={&title_id}
        >
            <div class={HEADER.default_classes()}>
                {select_all_label.as_deref().map(|label| view! {
                    <input
                        type="checkbox"
                        class={ElementKind::CHECKBOX.default_classes()}
                        aria-label={label}
                        data-kxed-transfer-all=""
                        disabled={selectable == 0}
                    >
                })}
                <span id={&title_id}>{&panel.title}</span>
                <span class={COUNT.default_classes()} data-kxed-transfer-count={&count_str}>{&count_str}</span>
            </div>
            {body}
        </section>
    });
}

fn render_search_input(
    transfer: &Transfer,
    ctx: &ClosureCtx<'_>,
    target: &str,
    search: &str,
    title: &str,
    sink: &mut RenderSink<'_>,
) {
    let placeholder = transfer.search_placeholder.get(ctx);
    let aria_label = ctx.sdui_with("sdui-transfer-search", &[("title", title.into())]);
    let model = format!("field:{target}:search");
    let debounce = transfer.field.debounce.get(ctx).as_millis().to_string();
    sink.render(view! {
        <input
            class={ElementKind::OPTIONS_SEARCH.default_classes()}
            type="search"
            value={search}
            placeholder={&placeholder}
            aria-label={&aria_label}
            data-livecell-model={&model}
            data-livecell-events="input"
            data-livecell-debounce={&debounce}
        >
    });
}

/// 移动按钮默认禁用，插件在对侧栏有勾选项时才放开，没有脚本时不会发出空移动。
fn render_move_button(to: Side, label: &str, interactive: bool, sink: &mut RenderSink<'_>) {
    let icon = match to {
        Side::Target => crate::sdui::icons::chevron_right(),
        Side::Source => crate::sdui::icons::chevron_left(),
    };
    let mut attrs = AttrBag::new()
        .attr("type", "button")
        .aria("label", label)
        .boolean("disabled", true);
    if interactive {
        attrs = attrs.data("kxed-transfer-move", to.token());
    }
    sink.render(view! {
        <button ..attrs>{icon}</button>
    });
}

fn render_load_more(label: &str, target: &str, search: &str, sink: &mut RenderSink<'_>) {
    let params =
        serde_json::to_string(&[target, search]).expect("transfer load more params serialize");
    sink.render(view! {
        <button
            class={ElementKind::SELECT_MORE.default_classes()}
            type="button"
            data-livecell-click={crate::sdui::FIELD_LOAD_MORE}
            data-livecell-params={&params}
        >
            {label}
        </button>
    });
}

fn render_empty(text: &str, sink: &mut RenderSink<'_>) {
    sink.render(view! {
        <p class={ElementKind::SELECT_STATUS.default_classes()} role="status">{text}</p>
    });
}
