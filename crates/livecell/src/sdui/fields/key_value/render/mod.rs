//! KeyValue 的渲染：表头、行、行内按钮与新增按钮。

mod parts;

use super::codec::entries_from_store;
use super::{KeyValue, KeyValueEntry, RowPlan};
use crate::sdui::fields::{item_button_label, render_button, text_button, wire};
use crate::sdui::schema::{
    ClosureCtx, ElementKind, Size, field::FieldChrome, prepared::PreparedField, shape::Leaf,
};
use crate::sdui::store::rendered::RenderedCollection;
use crate::sdui::{AttrBagExt, Lazy, PreEscaped, RenderSink, render_to_string, view};
use parts::{render_delete_button, render_headings, render_key_control, render_step};
use serde_json::{Value, json};

const MONEY_VALUE_STYLE: &str = "font-variant-numeric:tabular-nums;text-align:end";

impl KeyValue {
    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let prepared = self.field.prepare(ctx).shaped(Leaf::Area);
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
            let control_class = ElementKind::KEY_VALUE.default_classes();
            let add_text = plan.interactive.then(|| self.add_text(&ctx));
            let add_size = self.field.size.get(&ctx);
            let headings = (!resolved.is_empty())
                .then(|| self.headings(&ctx))
                .flatten();
            let prepared_ref = &prepared;
            let ctx_ref = &ctx;
            let plan_ref = &plan;
            let target_ref = target.as_str();
            let resolved_ref = resolved.as_slice();
            let identities_ref = identities.as_slice();
            let keys_ref = keys.as_slice();
            let add_ref = add.as_str();
            let add_params_ref = &add_params;
            let add_text_ref = add_text.as_deref();
            let headings_ref = headings.as_ref();
            render_to_string(|s| {
                s.render(view! {
                    <div class=control_class>
                        @match headings_ref {
                            Some((key, value)) => {
                                {Lazy::new(|s2: &mut RenderSink<'_>| render_headings(key, value, s2))}
                            },
                            None => {},
                        }
                        {Lazy::new(|s2: &mut RenderSink<'_>| {
                            let rows = resolved_ref
                                .iter()
                                .zip(identities_ref.iter().cloned())
                                .zip(keys_ref.iter().cloned())
                                .enumerate();
                            for (index, (((key, value), identity), morph)) in rows {
                                let row = Row {
                                    entry: (key.as_str(), value.as_str()),
                                    index,
                                    morph,
                                    identity,
                                    target: target_ref,
                                    size: add_size,
                                };
                                self.render_row(prepared_ref, ctx_ref, &row, plan_ref, s2);
                            }
                        })}
                        @match add_text_ref {
                            Some(add_text) => {
                                {Lazy::new(|s2: &mut RenderSink<'_>| {
                                    render_button(&wire(text_button(add_text, add_size), add_ref, add_params_ref), s2);
                                })}
                            },
                            None => {},
                        }
                    </div>
                });
            })
        };
        prepared.wrap(PreEscaped(control), FieldChrome::Group, None, sink);
    }

    /// store 里已有的数组、JSON object 或 JSON 对象字符串优先，声明的 entries 只是 default；第二项表示本次需由 runtime 物化为数组。
    fn resolve_entries(&self, ctx: &ClosureCtx<'_>, name: &str) -> (Vec<KeyValueEntry>, bool) {
        let cfg = self.snapshot_config();
        if let Some(stored) = ctx.get(name)
            && let Some((entries, declared)) = entries_from_store(stored, &cfg)
            && (!declared || cfg.as_object || cfg.as_json_string)
        {
            let used = declared && !entries.is_empty();
            return (entries, used);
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
                .base_style(MONEY_VALUE_STYLE);
        }
        let row_class = ElementKind::KEY_VALUE_ROW.default_classes();
        let row_key = format!("key-value:{name}:{}", row.morph);
        let key_attrs = cell("key");
        let target = row.target;
        let key_attrs_cell = std::cell::Cell::new(Some(key_attrs));
        sink.render(view! {
            <div class=row_class data-livecell-key=row_key.as_str()>
                {Lazy::new(|s: &mut RenderSink<'_>| {
                    if let Some(attrs) = key_attrs_cell.take() {
                        render_key_control(attrs, name, index, key, plan, s);
                    }
                })}
                <input ..value_attrs>
                <div class=KEY_VALUE_ACTIONS>
                    {Lazy::new(|s2: &mut RenderSink<'_>| {
                        let item = row_name(ctx, plan, key, index);
                        let named = |message: &str| item_button_label(ctx, message, &item);
                        if plan.reorderable && plan.count > 1 {
                            let reorder = self.reorder_name(ctx);
                            let (up, down) =
                                (named("sdui-move-up-item"), named("sdui-move-down-item"));
                            render_step(&reorder, &up, target, row, -1, index == 0, s2);
                            render_step(&reorder, &down, target, row, 1, index + 1 == plan.count, s2);
                        }
                        if plan.interactive {
                            let remove = named("sdui-remove-item");
                            render_delete_button(&self.delete_name(ctx), &remove, target, row, s2);
                        }
                    })}
                </div>
            </div>
        });
    }
}

/// 行的条目名取页面上看得见的键：下拉键取选项文字，空键取行序号。
fn row_name(ctx: &ClosureCtx<'_>, plan: &RowPlan, key: &str, index: usize) -> String {
    let shown = plan
        .key_options
        .as_deref()
        .filter(|_| plan.editable_keys)
        .and_then(|options| options.iter().find(|(value, _, _)| value == key))
        .map_or(key, |(_, label, _)| label.as_str());
    if shown.is_empty() {
        crate::sdui::i18n::count(ctx, "sdui-item-position", index + 1)
    } else {
        shown.to_string()
    }
}

/// 行内按钮收进一格：每行恰好三格，与表头三格落在同一组网格列上，上下移按钮的有无不会让输入框错位。
const KEY_VALUE_ACTIONS: &str = "kxed-key-value-actions kxed-button-group";

/// 一行的渲染输入：展示的键值、位置、morph key、随 `$field.*` 按钮发出的条目身份，以及整组共用的集合目标。
struct Row<'a> {
    entry: (&'a str, &'a str),
    index: usize,
    morph: String,
    identity: Option<Value>,
    target: &'a str,
    size: Size,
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

fn declared_items(resolved: &[(String, String)]) -> Vec<Value> {
    resolved
        .iter()
        .map(|(key, value)| json!({"key": key, "value": value}))
        .collect()
}
