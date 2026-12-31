//! Repeater 的条目按钮。`$field.*` 由 runtime 直接改 store，自定义动作名则转发给组件，两者的参数形状不同，因此每个按钮都按动作名分支。

use super::RepeaterLayout;
use crate::sdui::fields::{
    CollectionIcon, collection_item_scope, collection_located_params, item_button_label,
    render_button, render_collection_action_button, render_collection_step_button,
    render_collection_toggle_button, text_button, wire,
};
use crate::sdui::schema::{
    Closure, ClosureCtx, ElementKind, SchemaSource, Size, prepared::PreparedField,
};
use crate::sdui::{AttrBag, AttrBagExt, Lazy, RenderSink, view};
use serde_json::{Value, json};

impl super::Repeater {
    /// 只有固定条目（`items`、`items_with`）而没有条目模板时，新增只会加出一条没有字段的空条目。
    pub(super) fn addable_shape(&self, ctx: &ClosureCtx<'_>, count: usize) -> bool {
        (self.has_template || self.add_action.is_some())
            && self
                .max_items
                .as_ref()
                .is_none_or(|max| count < max.get(ctx))
    }
}

/// 一次渲染里每条 item 能出现哪些按钮。条数上下限与 reorderable 都在这里定死，三种排布形态因此共用同一份判定。
pub(super) struct ItemPlan {
    pub count: usize,
    pub reorderable: bool,
    pub deletable: bool,
    pub cloneable: bool,
    pub addable: bool,
    pub collapsible: bool,
    pub collapsed: bool,
    /// 收起时第一条例外。
    pub first_open: bool,
    /// 复制交给 `$field.duplicate` 时，条目渲染要顺带记下页面可见的字段路径登记给 runtime。
    pub clone_payload: bool,
    /// 每个条目随集合按钮发出的身份，按渲染下标排列。
    pub identities: Vec<Option<Value>>,
    /// `ClosureCtx::item_path` 换算后的集合目标，整组条目按钮共用，只进 `$field.*` 参数。
    pub target: String,
}

impl ItemPlan {
    /// 条数不足两条时没有可换的位置，手柄与拖放属性都不输出。
    pub(super) fn draggable(&self) -> bool {
        self.reorderable && self.count > 1
    }
}

/// 条目外壳，是以条目名称命名的分组。折叠开关只切条目的局部状态，因此 `x-data` 挂在条目而不是整个字段上。
pub(super) fn item_shell_attrs(
    kind: ElementKind,
    prepared: &PreparedField<'_>,
    key: &str,
    label: &str,
    index: usize,
    plan: &ItemPlan,
    sink: &mut RenderSink<'_>,
) -> AttrBag {
    let mut shell = AttrBag::new()
        .class(kind.default_classes())
        .data("livecell-key", format!("repeater:{}:{key}", prepared.name))
        .role("group")
        .aria("label", label);
    if plan.draggable() {
        shell = shell.data("livecell-reorder-index", index.to_string());
    }
    if !plan.collapsible {
        return shell;
    }
    collection_item_scope(
        shell,
        plan.collapsed && !(plan.first_open && index == 0),
        sink,
    )
}

pub(super) fn item_count(value: Option<&Value>) -> usize {
    match value {
        Some(Value::Array(items)) => items.len(),
        Some(Value::String(text)) => serde_json::from_str::<Value>(text.trim())
            .ok()
            .and_then(|parsed| parsed.as_array().map(Vec::len))
            .unwrap_or(0),
        _ => 0,
    }
}

pub(super) fn action_name(
    action: &Option<Closure<String>>,
    default: &str,
    ctx: &ClosureCtx<'_>,
) -> String {
    action
        .as_ref()
        .map_or_else(|| default.to_string(), |action| action.get(ctx))
}

/// 一条 item 的全部按钮。上移下移在边界处禁用，删除受 `min_items` 约束。
/// `$field.*` 按钮带条目身份，服务端按身份在应用时的合并视图里找条目，同一次渲染上的第二次点击不会落到移了位的别条上。
pub(super) struct ItemActions<'a> {
    pub reorder: String,
    pub delete: String,
    pub add: String,
    /// 整组共用的集合目标 `ItemPlan::target`。
    pub name: &'a str,
    pub index: usize,
    pub key: &'a str,
    pub identity: Option<Value>,
    pub size: Size,
    /// 条目的可读名称，进每个按钮名。
    pub item: String,
}

impl ItemActions<'_> {
    pub(super) fn named(mut self, label: Option<String>) -> Self {
        if let Some(label) = label {
            self.item = label;
        }
        self
    }

    fn button_label(&self, ctx: &ClosureCtx<'_>, key: &str) -> String {
        item_button_label(ctx, key, &self.item)
    }

    pub(super) fn render(
        &self,
        plan: &ItemPlan,
        kind: ElementKind,
        ctx: &ClosureCtx<'_>,
        item_ctx: &ClosureCtx<'_>,
        custom: Option<&SchemaSource>,
        sink: &mut RenderSink<'_>,
    ) {
        sink.render(view! {
            <div class={kind.default_classes()}>
                {Lazy::new(|s| self.render_order_buttons(plan, ctx, s))}
                {Lazy::new(|s| self.render_item_buttons(plan, ctx, item_ctx, custom, s))}
            </div>
        });
    }

    /// 条目标题行最左的排序组；不能排序时不留空组。
    pub(super) fn render_order_group(
        &self,
        plan: &ItemPlan,
        ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        sink.render(view! {
            @if plan.draggable() {
                <div class="kxed-repeater-actions kxed-repeater-order">
                    {Lazy::new(|s| self.render_order_buttons(plan, ctx, s))}
                </div>
            }
        });
    }

    /// 拖动手柄与上移下移；不能排序时什么都不输出。
    fn render_order_buttons(
        &self,
        plan: &ItemPlan,
        ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        let (first, last) = (self.index == 0, self.index + 1 == plan.count);
        sink.render(view! {
            @if plan.draggable() {
                {Lazy::new(|s| self.render_drag_handle(s))}
                {Lazy::new(|s| self.render_step(-1, first, &self.button_label(ctx, "sdui-move-up-item"), s))}
                {Lazy::new(|s| self.render_step(1, last, &self.button_label(ctx, "sdui-move-down-item"), s))}
            }
        });
    }

    /// 复制、删除与应用自定义动作。
    pub(super) fn render_item_buttons(
        &self,
        plan: &ItemPlan,
        ctx: &ClosureCtx<'_>,
        item_ctx: &ClosureCtx<'_>,
        custom: Option<&SchemaSource>,
        sink: &mut RenderSink<'_>,
    ) {
        sink.render(view! {
            @if plan.cloneable {
                {Lazy::new(|s| self.render_clone_button(&self.button_label(ctx, "sdui-clone-item"), s))}
            }
            @if plan.deletable {
                {Lazy::new(|s| self.render_remove(&self.button_label(ctx, "sdui-remove-item"), s))}
            }
            @if let Some(custom) = custom {
                {Lazy::new(|s| custom.get(item_ctx).render(item_ctx, s))}
            }
        });
    }

    /// 只给指针用：键盘与读屏走上移下移。参数里的偏移由 `kxed:reorder` 在落下时改写。
    fn render_drag_handle(&self, sink: &mut RenderSink<'_>) {
        crate::sdui::bundles::push_ui_extras(sink);
        let params = self.step_params(0).to_string();
        sink.render(view! {
            <span class="kxed-repeater-drag" draggable="true" aria-hidden="true" data-livecell-reorder-params={&params}>
                {crate::sdui::icons::grip_vertical()}
            </span>
        });
    }

    /// 两种动作的参数形状不同，偏移量都在下标 2。
    fn step_params(&self, direction: i64) -> Value {
        if self.reorder.starts_with("$field.") {
            collection_located_params(
                self.name,
                self.index,
                vec![json!(direction)],
                self.identity.as_ref(),
            )
        } else {
            json!([self.index, self.key, direction])
        }
    }

    fn render_step(&self, direction: i8, edge: bool, label: &str, sink: &mut RenderSink<'_>) {
        let params = self.step_params(direction.into());
        render_collection_step_button(
            label,
            direction,
            edge,
            self.size,
            &self.reorder,
            &params,
            sink,
        );
    }

    fn render_remove(&self, label: &str, sink: &mut RenderSink<'_>) {
        let params = if self.delete.starts_with("$field.") {
            collection_located_params(self.name, self.index, Vec::new(), self.identity.as_ref())
        } else {
            json!([self.index, self.key, 0])
        };
        render_collection_action_button(
            label,
            CollectionIcon::Remove,
            self.size,
            &self.delete,
            &params,
            sink,
        );
    }

    /// 新增动作是 `$field.*` 时复制交给 `$field.duplicate`：副本取应用那一刻的条目值与渲染登记的字段，而不是渲染时写进按钮的快照。
    /// 自定义动作仍收到下标与 key，由组件自己找回记录。
    fn render_clone_button(&self, label: &str, sink: &mut RenderSink<'_>) {
        if self.add.starts_with("$field.") {
            let params = collection_located_params(
                self.name,
                self.index,
                Vec::new(),
                self.identity.as_ref(),
            );
            render_collection_action_button(
                label,
                CollectionIcon::Clone,
                self.size,
                crate::sdui::FIELD_DUPLICATE,
                &params,
                sink,
            );
            return;
        }
        render_collection_action_button(
            label,
            CollectionIcon::Clone,
            self.size,
            &self.add,
            &json!([self.index, self.key]),
            sink,
        );
    }
}

pub(super) fn render_add_button(
    action: &str,
    name: &str,
    plan: &ItemPlan,
    label: &str,
    layout: RepeaterLayout,
    size: crate::sdui::Size,
    sink: &mut RenderSink<'_>,
) {
    // 一维数组要推标量：`$field.add` 收到字符串会当成 block kind 建对象，因此传 null。
    let params = match (action.starts_with("$field."), layout) {
        (true, RepeaterLayout::Simple) => json!([plan.target, Value::Null]),
        (true, _) => json!([plan.target]),
        (false, _) => json!([name]),
    };
    render_button(&wire(text_button(label, size), action, &params), sink);
}

/// 折叠开关只切 Alpine 局部状态，不发请求：展开与否是一次性 UI 状态。
pub(super) fn render_toggle_button(
    item: &str,
    size: Size,
    ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    let label = item_button_label(ctx, "sdui-repeater-toggle-item", item);
    render_collection_toggle_button(&label, size, sink);
}
