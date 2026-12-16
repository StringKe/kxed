//! 零视觉占位的声明式表单联动组件：监听单个源字段变化并在浏览器端同步回填或清空目标字段，遵循 Alpine CSP 子集且不产出 `.kxed-field` 包装框。

use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure, SchemaComponent};
use crate::sdui::{bundles, view, AttrBag, AttrBagExt, RenderSink};
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Clone)]
enum EffectAction {
    Clear(Closure<String>),
    Set {
        target: Closure<String>,
        value: Closure<Value>,
    },
    MapField {
        target: Closure<String>,
        mapping: Closure<BTreeMap<String, Value>>,
    },
    FillFields {
        mapping: Closure<BTreeMap<String, BTreeMap<String, Value>>>,
    },
}

/// 声明式表单字段联动组件：默认编辑页初载仅记录初值而不覆盖，源字段被用户改动后才按序回填或清空目标字段。
#[derive(Clone)]
pub struct FormEffect {
    watch: Closure<String>,
    actions: Vec<EffectAction>,
    run_on_init: bool,
    visible: Closure<bool>,
}

impl FormEffect {
    /// 监听源字段 `field` 的值变化；位于 `Repeater` 行内时自动限定当前行作用域。
    pub fn watch(field: impl IntoClosure<String>) -> Self {
        Self {
            watch: field.into_closure(),
            actions: Vec::new(),
            run_on_init: false,
            visible: Closure::value(true),
        }
    }

    /// 源字段变化时清空目标字段（设为空字符串 `""`）。
    pub fn clear(mut self, target: impl IntoClosure<String>) -> Self {
        self.actions
            .push(EffectAction::Clear(target.into_closure()));
        self
    }

    /// 源字段变化时批量清空多个目标字段。
    pub fn clear_fields(mut self, targets: impl IntoIterator<Item = impl Into<String>>) -> Self {
        for target in targets {
            self.actions
                .push(EffectAction::Clear(Closure::value(target.into())));
        }
        self
    }

    /// 源字段变化时将目标字段设为固定值。
    pub fn set(mut self, target: impl IntoClosure<String>, value: impl Into<Value>) -> Self {
        self.actions.push(EffectAction::Set {
            target: target.into_closure(),
            value: Closure::value(value.into()),
        });
        self
    }

    /// 按源字段新值查静态映射表写入目标字段；映射表未命中当前值时保持目标字段不变。
    pub fn map_field(
        mut self,
        target: impl IntoClosure<String>,
        mapping: BTreeMap<String, Value>,
    ) -> Self {
        self.actions.push(EffectAction::MapField {
            target: target.into_closure(),
            mapping: Closure::value(mapping),
        });
        self
    }

    /// 按渲染上下文动态构造源值到目标值的映射表。
    pub fn map_field_with<F>(mut self, target: impl IntoClosure<String>, mapping: F) -> Self
    where
        F: Fn(&ClosureCtx<'_>) -> BTreeMap<String, Value> + Send + Sync + 'static,
    {
        self.actions.push(EffectAction::MapField {
            target: target.into_closure(),
            mapping: Closure::new(mapping),
        });
        self
    }

    /// 按源字段新值查映射表一次性回填多个目标字段（外层键为源值，内层为目标字段名到值）。
    pub fn fill_fields(mut self, mapping: BTreeMap<String, BTreeMap<String, Value>>) -> Self {
        self.actions.push(EffectAction::FillFields {
            mapping: Closure::value(mapping),
        });
        self
    }

    /// 按渲染上下文动态构造一对多回填映射表，无需把元数据塞进表单隐藏字段。
    pub fn fill_fields_with<F>(mut self, mapping: F) -> Self
    where
        F: Fn(&ClosureCtx<'_>) -> BTreeMap<String, BTreeMap<String, Value>> + Send + Sync + 'static,
    {
        self.actions.push(EffectAction::FillFields {
            mapping: Closure::new(mapping),
        });
        self
    }

    /// 允许在首次初始化时也立即执行一次联动动作；默认 `false` 以防编辑页水合覆盖已有值。
    pub fn run_on_init(mut self) -> Self {
        self.run_on_init = true;
        self
    }

    /// 控制本次渲染是否输出此联动组件。
    pub fn visible(mut self, visible: impl IntoClosure<bool>) -> Self {
        self.visible = visible.into_closure();
        self
    }

    /// 隐藏且不执行此联动组件。
    pub fn hidden(self) -> Self {
        self.hidden_if(true)
    }

    /// 按条件隐藏此联动组件（与 [`Self::visible`] 互反）。
    pub fn hidden_if(mut self, hidden: impl IntoClosure<bool>) -> Self {
        let hidden = hidden.into_closure();
        self.visible = Closure::new(move |ctx| !hidden.get(ctx));
        self
    }

    fn resolve_target(ctx: &ClosureCtx<'_>, target: &str) -> String {
        let qualified = ctx.qualify(target);
        ctx.item_path(&qualified)
    }

    fn serialize_config(&self, ctx: &ClosureCtx<'_>) -> Value {
        let watch_name = self.watch.get(ctx);
        let watch = Self::resolve_target(ctx, &watch_name);
        let actions: Vec<Value> = self
            .actions
            .iter()
            .map(|action| match action {
                EffectAction::Clear(target) => json!({
                    "kind": "clear",
                    "target": Self::resolve_target(ctx, &target.get(ctx)),
                }),
                EffectAction::Set { target, value } => json!({
                    "kind": "set",
                    "target": Self::resolve_target(ctx, &target.get(ctx)),
                    "value": value.get(ctx),
                }),
                EffectAction::MapField { target, mapping } => json!({
                    "kind": "mapField",
                    "target": Self::resolve_target(ctx, &target.get(ctx)),
                    "mapping": mapping.get(ctx),
                }),
                EffectAction::FillFields { mapping } => {
                    let resolved: BTreeMap<String, BTreeMap<String, Value>> = mapping
                        .get(ctx)
                        .into_iter()
                        .map(|(source_key, fields)| {
                            let targets = fields
                                .into_iter()
                                .map(|(field, val)| (Self::resolve_target(ctx, &field), val))
                                .collect();
                            (source_key, targets)
                        })
                        .collect();
                    json!({
                        "kind": "fillFields",
                        "mapping": resolved,
                    })
                }
            })
            .collect();
        json!({
            "watch": watch,
            "runOnInit": self.run_on_init,
            "actions": actions,
        })
    }
}

impl SchemaComponent for FormEffect {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        if !self.visible.get(ctx) || self.actions.is_empty() {
            return;
        }
        bundles::push_sdui_components(sink);
        let payload = self.serialize_config(ctx).to_string();
        let attrs = AttrBag::new()
            .bool_attr("hidden", true)
            .attr("aria-hidden", "true")
            .data("kxed-form-effect", payload)
            .attr("x-data", "kxedFormEffect()")
            .attr("x-effect", "sync()");
        sink.render(view! {
            <span ..attrs></span>
        });
    }
}
