//! Transfer 的 HTML。勾选状态只在浏览器里：插件据 `data-kxed-transfer-*` 标记维护全选半选、计数与移动按钮的可用性，点击移动时读根节点上的 `data-kxed-value` 算出新数组。

use super::items::render_list;
use super::source::Resolved;
use super::Transfer;
use crate::sdui::fields::pin_input::carrier::without_attrs;
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind};
use crate::sdui::{
    write_el, write_void_el, AttrBag, AttrBagExt, PreparedField, RenderSink, RenderSsr,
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
    let remove_label = |label: &str| ctx.sdui_with("sdui-remove-item", &[("item", label.into())]);
    let removal = (one_way && interactive).then_some((target.as_str(), values));
    let move_to = |title: &str| ctx.sdui_with("sdui-transfer-move-to", &[("title", title.into())]);
    let actions_attrs = AttrBag::new().class(ACTIONS.default_classes());

    write_el(sink, "div", &control, |s| {
        render_panel(
            name,
            Panel {
                side: Side::Source,
                title: titles[0].clone(),
                items: &source_items,
                interactive,
                ctx: &ctx,
            },
            s,
            |s| {
                if transfer.searchable.get(&ctx) {
                    render_search_input(transfer, &ctx, &target, &search, &titles[0], s);
                }
                render_list(
                    name,
                    Side::Source,
                    &source_items,
                    interactive,
                    None,
                    &remove_label,
                    s,
                );
                if source_items.is_empty() {
                    render_empty(&transfer.labels.empty.get(&ctx), s);
                }
                if has_more {
                    render_load_more(&transfer.labels.load_more.get(&ctx), &target, &search, s);
                }
            },
        );
        write_el(s, "div", &actions_attrs, |s| {
            render_move_button(Side::Target, &move_to(&titles[1]), interactive, s);
            if !one_way {
                render_move_button(Side::Source, &move_to(&titles[0]), interactive, s);
            }
        });
        render_panel(
            name,
            Panel {
                side: Side::Target,
                title: titles[1].clone(),
                items: &target_items,
                interactive: interactive && !one_way,
                ctx: &ctx,
            },
            s,
            |s| {
                render_list(
                    name,
                    Side::Target,
                    &target_items,
                    interactive,
                    removal,
                    &remove_label,
                    s,
                );
                if target_items.is_empty() {
                    render_empty(&transfer.labels.empty.get(&ctx), s);
                }
            },
        );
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

fn render_panel(
    name: &str,
    panel: Panel<'_>,
    sink: &mut RenderSink<'_>,
    body: impl FnOnce(&mut RenderSink<'_>),
) {
    let side = panel.side.token();
    let title_id = format!("{name}-{side}-title");
    let selectable = panel.items.iter().filter(|item| !item.disabled).count();
    let section_attrs = AttrBag::new()
        .class(PANEL.default_classes())
        .data("kxed-side", side)
        .aria("labelledby", &title_id);
    let header_attrs = AttrBag::new().class(HEADER.default_classes());
    let title_attrs = AttrBag::new().id(&title_id);
    let count_str = panel.items.len().to_string();
    let count_attrs = AttrBag::new()
        .class(COUNT.default_classes())
        .data("kxed-transfer-count", &count_str);
    write_el(sink, "section", &section_attrs, |s| {
        write_el(s, "div", &header_attrs, |s| {
            if panel.interactive {
                let mut all = AttrBag::new()
                    .attr("type", "checkbox")
                    .class(ElementKind::CHECKBOX.default_classes())
                    .aria(
                        "label",
                        panel.ctx.sdui_with(
                            "sdui-transfer-select-all",
                            &[("title", panel.title.as_str().into())],
                        ),
                    )
                    .data("kxed-transfer-all", "");
                if selectable == 0 {
                    all = all.boolean("disabled", true);
                }
                write_void_el(s.buf, "input", &all);
            }
            write_el(s, "span", &title_attrs, |s| {
                s.buf.push_escaped(&panel.title);
            });
            write_el(s, "span", &count_attrs, |s| {
                s.buf.push_escaped(&count_str);
            });
        });
        body(s);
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
    let attrs = AttrBag::new()
        .class(ElementKind::OPTIONS_SEARCH.default_classes())
        .attr("type", "search")
        .attr("value", search)
        .attr("placeholder", transfer.search_placeholder.get(ctx))
        .aria(
            "label",
            ctx.sdui_with("sdui-transfer-search", &[("title", title.into())]),
        )
        .data("livecell-model", format!("field:{target}:search"))
        .data("livecell-events", "input")
        .data(
            "livecell-debounce",
            transfer.field.debounce.get(ctx).as_millis().to_string(),
        );
    write_void_el(sink.buf, "input", &attrs);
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
    write_el(sink, "button", &attrs, |s| {
        icon.render_to(s);
    });
}

fn render_load_more(label: &str, target: &str, search: &str, sink: &mut RenderSink<'_>) {
    let attrs = AttrBag::new()
        .class(ElementKind::SELECT_MORE.default_classes())
        .attr("type", "button")
        .data("livecell-click", crate::sdui::FIELD_LOAD_MORE)
        .data(
            "livecell-params",
            serde_json::to_string(&[target, search]).expect("transfer load more params serialize"),
        );
    write_el(sink, "button", &attrs, |s| {
        s.buf.push_escaped(label);
    });
}

fn render_empty(text: &str, sink: &mut RenderSink<'_>) {
    let attrs = AttrBag::new()
        .class(ElementKind::SELECT_STATUS.default_classes())
        .role("status");
    write_el(sink, "p", &attrs, |s| {
        s.buf.push_escaped(text);
    });
}
