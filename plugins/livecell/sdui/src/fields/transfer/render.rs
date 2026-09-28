//! Transfer 的 HTML。勾选状态只在浏览器里：插件据 `data-kxed-transfer-*` 标记维护全选半选、
//! 计数与移动按钮的可用性，点击移动时读根节点上的 `data-kxed-value` 算出新数组。

use super::source::Resolved;
use super::Transfer;
use crate::fields::autocomplete::listbox::size_token;
use crate::fields::choice::OptionText;
use crate::schema::{Closure, ClosureCtx, ElementKind};
use crate::{
    Html, HtmlButton, HtmlDiv, HtmlInput, HtmlLabel, HtmlLi, HtmlP, HtmlSection, HtmlSpan, HtmlUl,
    PreparedField, ToHtml,
};
use serde_json::Value;

const PANEL: ElementKind = ElementKind::new("kxed-transfer-panel");
const HEADER: ElementKind = ElementKind::new("kxed-transfer-header");
const LIST: ElementKind = ElementKind::new("kxed-transfer-list");
const ACTIONS: ElementKind = ElementKind::new("kxed-transfer-actions");
const COUNT: ElementKind = ElementKind::new("kxed-transfer-count");
const REMOVE: ElementKind = ElementKind::new("kxed-transfer-remove");

pub(super) struct Labels {
    pub load_more: Closure<String>,
    pub empty: Closure<String>,
}

impl Default for Labels {
    fn default() -> Self {
        Self {
            load_more: Closure::value("Load more".to_string()),
            empty: Closure::value("No data".to_string()),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Source,
    Target,
}

impl Side {
    fn token(self) -> &'static str {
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
}

pub(super) fn render(transfer: &Transfer, prepared: &PreparedField<'_>, values: &[String]) -> Html {
    let ctx = prepared.ctx();
    let name = prepared.name.as_str();
    let target = ctx.item_path(name);
    let interactive = !transfer.field.disabled.get(&ctx) && !transfer.field.readonly.get(&ctx);
    let one_way = transfer.one_way.get(&ctx);
    let search = crate::fields::autocomplete::listbox::store_text(&ctx, &format!("{name}:search"));
    let (source_items, has_more) = source_page(transfer, &ctx, values, &search);
    let target_items = target_items(transfer, &ctx, values);
    let titles = [transfer.titles[0].get(&ctx), transfer.titles[1].get(&ctx)];
    let value_json = serde_json::to_string(values).expect("transfer value serializes");
    let mut control = prepared
        .control_attributes()
        .without("required")
        .without("disabled")
        .without("readonly")
        .without("placeholder");
    control = control.role("group").data("kxed-value", value_json);
    if interactive {
        control = control.data("livecell-transfer", &target);
    }
    let mut root = HtmlDiv::new().with_attributes(control).id(name);
    if let Some(size) = transfer.size {
        root = root.data("kxed-size", size_token(size));
    }
    let mut source = panel(
        name,
        Panel {
            side: Side::Source,
            title: titles[0].clone(),
            items: &source_items,
            interactive,
        },
    );
    if transfer.searchable.get(&ctx) {
        source = source.child(search_input(transfer, &ctx, &target, &search, &titles[0]));
    }
    source = source.child(list(name, Side::Source, &source_items, interactive, None));
    if source_items.is_empty() {
        source = source.child(empty(&transfer.labels.empty.get(&ctx)));
    }
    if has_more {
        source = source.child(load_more(
            &transfer.labels.load_more.get(&ctx),
            &target,
            &search,
        ));
    }
    let removal = (one_way && interactive).then_some((target.as_str(), values));
    let mut target_panel = panel(
        name,
        Panel {
            side: Side::Target,
            title: titles[1].clone(),
            items: &target_items,
            interactive: interactive && !one_way,
        },
    )
    .child(list(
        name,
        Side::Target,
        &target_items,
        interactive,
        removal,
    ));
    if target_items.is_empty() {
        target_panel = target_panel.child(empty(&transfer.labels.empty.get(&ctx)));
    }
    let mut actions = HtmlDiv::new()
        .class(ACTIONS.default_classes())
        .child(move_button(Side::Target, &titles[1], interactive));
    if !one_way {
        actions = actions.child(move_button(Side::Source, &titles[0], interactive));
    }
    root.child(source)
        .child(actions)
        .child(target_panel)
        .to_html()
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

fn panel(name: &str, panel: Panel<'_>) -> HtmlSection {
    let side = panel.side.token();
    let title_id = format!("{name}-{side}-title");
    let selectable = panel.items.iter().filter(|item| !item.disabled).count();
    let mut header = HtmlDiv::new().class(HEADER.default_classes());
    if panel.interactive {
        let mut all = HtmlInput::new()
            .r#type("checkbox")
            .class(ElementKind::CHECKBOX.default_classes())
            .aria("label", format!("Select all {}", panel.title))
            .data("kxed-transfer-all", "");
        if selectable == 0 {
            all = all.disabled();
        }
        header = header.child(all);
    }
    header = header
        .child(
            HtmlSpan::new()
                .id(&title_id)
                .child(Html::text(&panel.title)),
        )
        .child(
            HtmlSpan::new()
                .class(COUNT.default_classes())
                .data("kxed-transfer-count", panel.items.len().to_string())
                .child(Html::text(&panel.items.len().to_string())),
        );
    HtmlSection::new()
        .class(PANEL.default_classes())
        .data("kxed-side", side)
        .aria("labelledby", title_id)
        .child(header)
}

fn search_input(
    transfer: &Transfer,
    ctx: &ClosureCtx<'_>,
    target: &str,
    search: &str,
    title: &str,
) -> HtmlInput {
    HtmlInput::new()
        .class(ElementKind::OPTIONS_SEARCH.default_classes())
        .r#type("search")
        .value(search)
        .placeholder(transfer.search_placeholder.get(ctx))
        .aria("label", format!("Search {title}"))
        .data("livecell-model", format!("field:{target}:search"))
        .data("livecell-events", "input")
        .data(
            "livecell-debounce",
            transfer.field.debounce.get(ctx).to_string(),
        )
}

/// 单向模式下目标栏的每一项带一个移除按钮，参数里是移除这一项后的完整数组。
fn list(
    name: &str,
    side: Side,
    items: &[Resolved],
    interactive: bool,
    removal: Option<(&str, &[String])>,
) -> HtmlUl {
    let checkable = interactive && removal.is_none();
    let rows = items.iter().map(|item| {
        let text = OptionText::plain(&item.label).describe(item.description.as_deref());
        let mut row = HtmlLi::new().data(
            "livecell-key",
            format!("transfer:{name}:{}:{}", side.token(), item.key),
        );
        if checkable {
            let mut input = HtmlInput::new()
                .r#type("checkbox")
                .class(ElementKind::CHECKBOX.default_classes())
                .value(&item.key)
                .data("kxed-transfer-item", "");
            if item.disabled {
                input = input.disabled();
            }
            row = row.child(HtmlLabel::new().child(input).child(text.render()));
        } else {
            row = row.child(HtmlSpan::new().child(text.render()));
        }
        if let Some((target, values)) = removal.filter(|_| !item.disabled) {
            let rest: Vec<&String> = values.iter().filter(|value| *value != &item.key).collect();
            let params =
                serde_json::to_string(&(target, rest)).expect("transfer remove params serialize");
            row = row.child(
                HtmlButton::new()
                    .r#type("button")
                    .class(REMOVE.default_classes())
                    .aria("label", format!("Remove {}", item.label))
                    .data("livecell-click", crate::FIELD_SELECT)
                    .data("livecell-params", params)
                    .child(Html::text("×")),
            );
        }
        row.to_html()
    });
    HtmlUl::new()
        .class(LIST.default_classes())
        .aria("labelledby", format!("{name}-{}-title", side.token()))
        .children(rows)
}

/// 移动按钮默认禁用，插件在对侧栏有勾选项时才放开，没有脚本时不会发出空移动。
fn move_button(to: Side, title: &str, interactive: bool) -> HtmlButton {
    let symbol = match to {
        Side::Target => "›",
        Side::Source => "‹",
    };
    let mut button = HtmlButton::new()
        .r#type("button")
        .aria("label", format!("Move to {title}"))
        .disabled()
        .child(Html::text(symbol));
    if interactive {
        button = button.data("kxed-transfer-move", to.token());
    }
    button
}

fn load_more(label: &str, target: &str, search: &str) -> HtmlButton {
    HtmlButton::new()
        .class(ElementKind::SELECT_MORE.default_classes())
        .r#type("button")
        .data("livecell-click", crate::FIELD_LOAD_MORE)
        .data(
            "livecell-params",
            serde_json::to_string(&[target, search]).expect("transfer load more params serialize"),
        )
        .child(Html::text(label))
}

fn empty(text: &str) -> HtmlP {
    HtmlP::new()
        .class(ElementKind::SELECT_STATUS.default_classes())
        .role("status")
        .child(Html::text(text))
}
