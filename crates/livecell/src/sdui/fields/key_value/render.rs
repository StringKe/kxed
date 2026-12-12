//! KeyValue 的渲染：表头、行、行内按钮与新增按钮。

use super::codec::entries_from_store;
use super::{KeyValue, KeyValueEntry, RowPlan};
use crate::sdui::schema::{field::FieldChrome, prepared::PreparedField, ClosureCtx, ElementKind};
use crate::sdui::store::rendered::RenderedCollection;
use crate::sdui::{
    render_to_string, write_el, write_void_el, AttrBag, AttrBagExt, PreEscaped, RenderSink,
};
use serde_json::{json, Value};

const MONEY_VALUE_STYLE: &str = "font-variant-numeric:tabular-nums;text-align:right";

impl KeyValue {
    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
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
            let control_attrs = AttrBag::new().class(ElementKind::KEY_VALUE.default_classes());
            render_to_string(|s| {
                write_el(s, "div", &control_attrs, |s2| {
                    if let Some((key, value)) = self.headings(&ctx) {
                        render_headings(&key, &value, s2);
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
                        self.render_row(&prepared, &ctx, &row, &plan, s2);
                    }
                    if plan.interactive {
                        let btn_attrs = AttrBag::new()
                            .class(ElementKind::KEY_VALUE_ADD.default_classes())
                            .attr("type", "button")
                            .data("livecell-click", add)
                            .data("livecell-params", encode(&add_params));
                        let add_text = self.add_text(&ctx);
                        write_el(s2, "button", &btn_attrs, |s3| s3.buf.push_escaped(&add_text));
                    }
                });
            })
        };
        prepared.wrap(PreEscaped(control), FieldChrome::Group, None, sink);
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

    fn render_row(
        &self,
        prepared: &PreparedField<'_>,
        ctx: &ClosureCtx<'_>,
        row: &Row<'_>,
        plan: &RowPlan,
        sink: &mut RenderSink<'_>,
    ) {
        let (key, value) = row.entry;
        let index = row.index;
        let name = prepared.name.as_str();
        let cell = |part: &str| {
            prepared
                .control_attributes_for_resolved(&ctx.item_path(&format!("{name}.{index}.{part}")))
        };
        let mut value_attrs = cell("value")
            .attr("type", "text")
            .name(format!("{name}[{index}][value]"))
            .attr("value", value)
            .aria("label", &plan.value_aria_label)
            .attr("placeholder", &plan.value_placeholder);
        if plan.value_money {
            value_attrs = value_attrs
                .attr("inputmode", "decimal")
                .attr("style", MONEY_VALUE_STYLE);
        }
        let row_attrs = AttrBag::new()
            .class(ElementKind::KEY_VALUE_ROW.default_classes())
            .data("livecell-key", format!("key-value:{name}:{}", row.morph));
        let actions_attrs = AttrBag::new().class(KEY_VALUE_ACTIONS);
        let target = row.target;
        write_el(sink, "div", &row_attrs, |s| {
            render_key_control(cell("key"), name, index, key, plan, s);
            write_void_el(s.buf, "input", &value_attrs);
            write_el(s, "div", &actions_attrs, |s2| {
                if plan.reorderable {
                    let reorder = self.reorder_name(ctx);
                    if index > 0 {
                        render_step(&reorder, &ctx.sdui("sdui-move-up"), target, row, -1, s2);
                    }
                    if index + 1 < plan.count {
                        render_step(&reorder, &ctx.sdui("sdui-move-down"), target, row, 1, s2);
                    }
                }
                if plan.interactive {
                    render_delete_button(&self.delete_name(ctx), target, row, ctx, s2);
                }
            });
        });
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
fn render_headings(key: &str, value: &str, sink: &mut RenderSink<'_>) {
    let attrs = AttrBag::new().class(ElementKind::KEY_VALUE_HEAD.default_classes());
    write_el(sink, "div", &attrs, |s| {
        render_heading(key, s);
        render_heading(value, s);
        render_heading("", s);
    });
}

fn render_heading(text: &str, sink: &mut RenderSink<'_>) {
    let mut attrs = AttrBag::new().class(ElementKind::KEY_VALUE_HEADING.default_classes());
    if text.is_empty() {
        attrs = attrs.aria("hidden", "true");
        write_el(sink, "span", &attrs, |_| {});
    } else {
        write_el(sink, "span", &attrs, |s| s.buf.push_escaped(text));
    }
}

fn render_step(
    action: &str,
    label: &str,
    name: &str,
    row: &Row<'_>,
    direction: i8,
    sink: &mut RenderSink<'_>,
) {
    let params = if action.starts_with("$field.") {
        row.located(name, Some(json!(direction)))
    } else {
        json!([row.index, row.entry.0, direction])
    };
    let attrs = AttrBag::new()
        .class(ElementKind::KEY_VALUE_REORDER.default_classes())
        .attr("type", "button")
        .aria("label", label)
        .data("livecell-click", action)
        .data("livecell-params", encode(&params));
    write_el(sink, "button", &attrs, |s| s.buf.push_escaped(label));
}

fn render_delete_button(
    action: &str,
    name: &str,
    row: &Row<'_>,
    ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    let params = if action.starts_with("$field.") {
        row.located(name, None)
    } else {
        json!([row.index, row.entry.0])
    };
    let attrs = AttrBag::new()
        .class(ElementKind::KEY_VALUE_DELETE.default_classes())
        .attr("type", "button")
        .aria("label", ctx.sdui("sdui-key-value-remove"))
        .data("livecell-click", action)
        .data("livecell-params", encode(&params));
    let label = ctx.sdui("sdui-remove");
    write_el(sink, "button", &attrs, |s| s.buf.push_escaped(&label));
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
    attrs: AttrBag,
    name: &str,
    index: usize,
    key: &str,
    plan: &RowPlan,
    sink: &mut RenderSink<'_>,
) {
    if let Some(options) = &plan.key_options {
        if plan.editable_keys && plan.interactive {
            let select_attrs = attrs
                .name(format!("{name}[{index}][key]"))
                .aria("label", &plan.key_aria_label);
            write_el(sink, "select", &select_attrs, |s| {
                if !plan.key_placeholder.is_empty() {
                    let mut p_attrs = AttrBag::new();
                    if key.is_empty() {
                        p_attrs = p_attrs.boolean("selected", true);
                    }
                    p_attrs = p_attrs.attr("value", "");
                    write_el(s, "option", &p_attrs, |s2| {
                        s2.buf.push_escaped(&plan.key_placeholder);
                    });
                }
                let mut matched = key.is_empty();
                for (opt_val, opt_label, disabled) in options {
                    let mut o_attrs = AttrBag::new();
                    if *disabled {
                        o_attrs = o_attrs.boolean("disabled", true);
                    }
                    if opt_val == key {
                        o_attrs = o_attrs.boolean("selected", true);
                        matched = true;
                    }
                    o_attrs = o_attrs.attr("value", opt_val);
                    write_el(s, "option", &o_attrs, |s2| s2.buf.push_escaped(opt_label));
                }
                if !matched {
                    let o_attrs = AttrBag::new().boolean("selected", true).attr("value", key);
                    write_el(s, "option", &o_attrs, |s2| s2.buf.push_escaped(key));
                }
            });
            return;
        }
    }
    let mut input_attrs = attrs
        .attr("type", "text")
        .name(format!("{name}[{index}][key]"))
        .attr("value", key)
        .aria("label", &plan.key_aria_label)
        .attr("placeholder", &plan.key_placeholder);
    if !plan.editable_keys {
        input_attrs = input_attrs.boolean("readonly", true);
    }
    write_void_el(sink.buf, "input", &input_attrs);
}
