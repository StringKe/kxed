//! KeyValue 的渲染：表头、行、行内按钮与新增按钮。

use super::codec::entries_from_store;
use super::{KeyValue, KeyValueEntry, RowPlan};
use crate::sdui::schema::{field::FieldChrome, prepared::PreparedField, ClosureCtx, ElementKind};
use crate::sdui::store::rendered::RenderedCollection;
use crate::sdui::{Html, HtmlButton, HtmlDiv, HtmlInput, HtmlOption, HtmlSelect, HtmlSpan, ToHtml};
use serde_json::{json, Value};

const MONEY_VALUE_STYLE: &str = "font-variant-numeric:tabular-nums;text-align:right";

impl KeyValue {
    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let prepared = self.field.prepare(ctx);
        let (resolved, rendered) = {
            let ctx = prepared.ctx();
            let (entries, declared) = self.resolve_entries(&ctx, &prepared.name);
            let resolved = entries
                .iter()
                .map(|entry| (entry.key.get(&ctx), entry.value.get(&ctx)))
                .collect::<Vec<_>>();
            let rendered = if declared {
                Some(RenderedCollection::Declared(declared_items(&resolved)))
            } else {
                matches!(ctx.get(&prepared.name), Some(Value::Array(_)))
                    .then_some(RenderedCollection::View)
            };
            (resolved, rendered)
        };
        let state = serde_json::to_string(&resolved).expect("key value state serializes");
        let prepared = prepared.with_state(state);
        if let Some(collection) = rendered.filter(|_| self.field.visible.get(&prepared.ctx())) {
            crate::sdui::schema::nested::register_rendered(ctx, &prepared.name, collection);
        }
        let control = {
            let ctx = prepared.ctx();
            let paths = ctx.item_paths_of(&prepared.name);
            let ctx = match &paths {
                Some(paths) => ctx.for_items(paths),
                None => ctx,
            };
            let plan = self.row_plan(&ctx, resolved.len());
            // 声明值渲染的行在 runtime 物化成同样的 `{key, value}`，身份按同一规则从这组值算出。
            let declared;
            let items = match ctx.get(&prepared.name) {
                Some(Value::Array(stored)) => stored.as_slice(),
                _ => {
                    declared = declared_items(&resolved);
                    declared.as_slice()
                }
            };
            let identities = crate::sdui::store::item_identities(items);
            let keys = crate::sdui::store::item_keys(items);
            let add = self.add_name(&ctx);
            let target = ctx.item_path(&prepared.name);
            let add_params = if add.starts_with("$field.") {
                json!([target])
            } else {
                json!([prepared.name.as_str()])
            };
            let mut control = HtmlDiv::new().class(ElementKind::KEY_VALUE.default_classes());
            if let Some((key, value)) = self.headings(&ctx) {
                control = control.child(headings(&key, &value));
            }
            let rows = resolved.iter().zip(identities).zip(keys).enumerate();
            for (index, (((key, value), identity), morph)) in rows {
                let row = Row {
                    entry: (key.as_str(), value.as_str()),
                    index,
                    morph,
                    identity,
                    target: &target,
                };
                control = control.child(self.row(&prepared, &ctx, &row, &plan));
            }
            if plan.interactive {
                control = control.child(
                    HtmlButton::new()
                        .class(ElementKind::KEY_VALUE_ADD.default_classes())
                        .r#type("button")
                        .data("livecell-click", add)
                        .data("livecell-params", encode(&add_params))
                        .child(Html::text(&self.add_text(&ctx))),
                );
            }
            control.to_html()
        };
        prepared.wrap(control, FieldChrome::Group, None)
    }

    /// store 里已有的数组或 JSON object 优先，声明的 entries 只是 default；第二项表示本次需由 runtime 物化为数组。
    fn resolve_entries(&self, ctx: &ClosureCtx<'_>, name: &str) -> (Vec<KeyValueEntry>, bool) {
        let cfg = self.snapshot_config();
        if let Some(stored) = ctx.get(name) {
            if let Some((entries, declared)) = entries_from_store(stored, cfg.money) {
                if !declared || cfg.as_object {
                    let used = declared && !entries.is_empty();
                    return (entries, used);
                }
            }
        }
        let declared = self.declared_entries(ctx);
        let used = !declared.is_empty();
        (declared, used)
    }

    fn row(
        &self,
        prepared: &PreparedField<'_>,
        ctx: &ClosureCtx<'_>,
        row: &Row<'_>,
        plan: &RowPlan,
    ) -> Html {
        let (key, value) = row.entry;
        let index = row.index;
        let name = prepared.name.as_str();
        let cell = |part: &str| {
            prepared
                .control_attributes_for_resolved(&ctx.item_path(&format!("{name}.{index}.{part}")))
        };
        let key_control = render_key_control(cell("key"), name, index, key, plan);
        let mut value_input = HtmlInput::new()
            .with_attributes(cell("value"))
            .r#type("text")
            .name(format!("{name}[{index}][value]"))
            .value(value)
            .aria("label", &plan.value_aria_label)
            .placeholder(&plan.value_placeholder);
        if plan.value_money {
            value_input = value_input
                .attr("inputmode", "decimal")
                .attr("style", MONEY_VALUE_STYLE);
        }
        let element = HtmlDiv::new()
            .class(ElementKind::KEY_VALUE_ROW.default_classes())
            .data("livecell-key", format!("key-value:{name}:{}", row.morph))
            .child(key_control)
            .child(value_input);
        let target = row.target;
        let mut actions = HtmlDiv::new().class(KEY_VALUE_ACTIONS);
        if plan.reorderable {
            let reorder = self.reorder_name(ctx);
            if index > 0 {
                actions = actions.child(step(&reorder, &ctx.sdui("sdui-move-up"), target, row, -1));
            }
            if index + 1 < plan.count {
                actions =
                    actions.child(step(&reorder, &ctx.sdui("sdui-move-down"), target, row, 1));
            }
        }
        if plan.interactive {
            actions = actions.child(delete_button(&self.delete_name(ctx), target, row, ctx));
        }
        element.child(actions).to_html()
    }
}

/// 行内按钮收进一格：每行恰好三格，与表头三格落在同一组网格列上，上下移按钮的有无不会让输入框错位。
const KEY_VALUE_ACTIONS: &str = "kxed-key-value-actions";

/// 一行的渲染输入：展示的键值、位置、morph key、随 `$field.*` 按钮发出的条目身份，以及整组共用的集合目标。
struct Row<'a> {
    entry: (&'a str, &'a str),
    index: usize,
    morph: String,
    identity: Option<Value>,
    target: &'a str,
}

impl Row<'_> {
    /// `[name, index, ...extra, identity?]`：身份让服务端在同一次渲染上的前一次点击移动了行时找回这一行。
    fn located(&self, name: &str, extra: Option<Value>) -> Value {
        let mut params = vec![json!(name), json!(self.index)];
        params.extend(extra);
        params.extend(self.identity.clone());
        Value::Array(params)
    }
}

/// 表头与行共用同一套列，因此第三格必须存在，否则动作列会把值列挤到表头之外。
fn headings(key: &str, value: &str) -> Html {
    HtmlDiv::new()
        .class(ElementKind::KEY_VALUE_HEAD.default_classes())
        .child(heading(key))
        .child(heading(value))
        .child(heading(""))
        .to_html()
}

fn heading(text: &str) -> HtmlSpan {
    let heading = HtmlSpan::new().class(ElementKind::KEY_VALUE_HEADING.default_classes());
    if text.is_empty() {
        return heading.aria("hidden", "true");
    }
    heading.child(Html::text(text))
}

fn step(action: &str, label: &str, name: &str, row: &Row<'_>, direction: i8) -> Html {
    let params = if action.starts_with("$field.") {
        row.located(name, Some(json!(direction)))
    } else {
        json!([row.index, row.entry.0, direction])
    };
    HtmlButton::new()
        .class(ElementKind::KEY_VALUE_REORDER.default_classes())
        .r#type("button")
        .aria("label", label)
        .data("livecell-click", action)
        .data("livecell-params", encode(&params))
        .child(Html::text(label))
        .to_html()
}

fn delete_button(action: &str, name: &str, row: &Row<'_>, ctx: &ClosureCtx<'_>) -> Html {
    let params = if action.starts_with("$field.") {
        row.located(name, None)
    } else {
        json!([row.index, row.entry.0])
    };
    HtmlButton::new()
        .class(ElementKind::KEY_VALUE_DELETE.default_classes())
        .r#type("button")
        .aria("label", ctx.sdui("sdui-key-value-remove"))
        .data("livecell-click", action)
        .data("livecell-params", encode(&params))
        .child(Html::text(&ctx.sdui("sdui-remove")))
        .to_html()
}

fn declared_items(resolved: &[(String, String)]) -> Vec<Value> {
    resolved
        .iter()
        .map(|(key, value)| json!({"key": key, "value": value}))
        .collect()
}

fn encode(params: &Value) -> String {
    serde_json::to_string(params).expect("key value params serialize")
}

fn render_key_control(
    attrs: crate::elements::HtmlAttributes,
    name: &str,
    index: usize,
    key: &str,
    plan: &RowPlan,
) -> Html {
    if let Some(options) = &plan.key_options {
        if plan.editable_keys && plan.interactive {
            let mut select = HtmlSelect::new()
                .with_attributes(attrs)
                .name(format!("{name}[{index}][key]"))
                .aria("label", &plan.key_aria_label);
            if !plan.key_placeholder.is_empty() {
                let mut placeholder = HtmlOption::new()
                    .value("")
                    .child(Html::text(&plan.key_placeholder));
                if key.is_empty() {
                    placeholder = placeholder.selected();
                }
                select = select.child(placeholder);
            }
            let mut matched = key.is_empty();
            for (opt_val, opt_label, disabled) in options {
                let mut option = HtmlOption::new()
                    .value(opt_val)
                    .child(Html::text(opt_label));
                if opt_val == key {
                    option = option.selected();
                    matched = true;
                }
                if *disabled {
                    option = option.disabled();
                }
                select = select.child(option);
            }
            if !matched {
                select = select.child(
                    HtmlOption::new()
                        .value(key)
                        .selected()
                        .child(Html::text(key)),
                );
            }
            return select.to_html();
        }
    }
    let mut input = HtmlInput::new()
        .with_attributes(attrs)
        .r#type("text")
        .name(format!("{name}[{index}][key]"))
        .value(key)
        .aria("label", &plan.key_aria_label)
        .placeholder(&plan.key_placeholder);
    if !plan.editable_keys {
        input = input.readonly();
    }
    input.to_html()
}
