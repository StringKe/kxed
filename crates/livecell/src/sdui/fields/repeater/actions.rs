//! Repeater 的条目按钮。`$field.*` 由 runtime 直接改 store，自定义动作名则转发给组件，两者的参数形状不同，因此每个按钮都按动作名分支。

use super::RepeaterLayout;
use crate::sdui::fields::{
    collection_located_params, encode_action_params, render_collection_action_button,
    render_collection_toggle_button,
};
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, SchemaSource};
use crate::sdui::{view, Lazy, RenderSink};
use serde_json::{json, Value};

/// 一次渲染里每条 item 能出现哪些按钮。条数上下限与 reorderable 都在这里定死，三种排布形态因此共用同一份判定。
pub(super) struct ItemPlan {
    pub count: usize,
    /// 字段禁用或只读时为假：不出任何集合按钮，条目里的子字段按禁用渲染。
    pub interactive: bool,
    pub reorderable: bool,
    pub deletable: bool,
    pub cloneable: bool,
    pub addable: bool,
    pub collapsible: bool,
    pub collapsed: bool,
    /// 复制交给 `$field.duplicate` 时，条目渲染要顺带记下页面可见的字段路径登记给 runtime。
    pub clone_payload: bool,
    /// 每个条目随集合按钮发出的身份，按渲染下标排列。
    pub identities: Vec<Option<Value>>,
    /// `ClosureCtx::item_path` 换算后的集合目标，整组条目按钮共用，只进 `$field.*` 参数。
    pub target: String,
}

pub(super) fn item_count(value: Option<&Value>) -> usize {
    value.and_then(Value::as_array).map_or(0, Vec::len)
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

/// 一条 item 的全部按钮。上移下移在边界处自动消失，删除受 `min_items` 约束。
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
}

impl ItemActions<'_> {
    pub(super) fn render(
        &self,
        plan: &ItemPlan,
        kind: ElementKind,
        ctx: &ClosureCtx<'_>,
        item_ctx: &ClosureCtx<'_>,
        custom: Option<&SchemaSource>,
        sink: &mut RenderSink<'_>,
    ) {
        let can_up = plan.reorderable && self.index > 0;
        let can_down = plan.reorderable && self.index + 1 < plan.count;
        sink.render(view! {
            <div class={kind.default_classes()}>
                @if can_up {
                    {Lazy::new(|s| self.render_step(-1, &ctx.sdui("sdui-move-up"), s))}
                }
                @if can_down {
                    {Lazy::new(|s| self.render_step(1, &ctx.sdui("sdui-move-down"), s))}
                }
                @if plan.cloneable {
                    {Lazy::new(|s| self.render_clone_button(&ctx.sdui("sdui-clone"), s))}
                }
                @if plan.deletable {
                    {Lazy::new(|s| self.render_remove(&ctx.sdui("sdui-remove"), s))}
                }
                @if let Some(custom) = custom {
                    {Lazy::new(|s| custom.get(item_ctx).render(item_ctx, s))}
                }
            </div>
        });
    }

    fn render_step(&self, direction: i8, label: &str, sink: &mut RenderSink<'_>) {
        let params = if self.reorder.starts_with("$field.") {
            collection_located_params(
                self.name,
                self.index,
                vec![json!(direction)],
                self.identity.as_ref(),
            )
        } else {
            json!([self.index, self.key, direction])
        };
        render_collection_action_button(label, &self.reorder, &params, None, sink);
    }

    fn render_remove(&self, label: &str, sink: &mut RenderSink<'_>) {
        let params = if self.delete.starts_with("$field.") {
            collection_located_params(self.name, self.index, Vec::new(), self.identity.as_ref())
        } else {
            json!([self.index, self.key, 0])
        };
        render_collection_action_button(
            label,
            &self.delete,
            &params,
            Some(ElementKind::REPEATER_REMOVE.default_classes()),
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
                crate::sdui::FIELD_DUPLICATE,
                &params,
                None,
                sink,
            );
            return;
        }
        render_collection_action_button(
            label,
            &self.add,
            &json!([self.index, self.key]),
            None,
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
    sink: &mut RenderSink<'_>,
) {
    // 一维数组要推标量：`$field.add` 收到字符串会当成 block kind 建对象，因此传 null。
    let params = match (action.starts_with("$field."), layout) {
        (true, RepeaterLayout::Simple) => json!([plan.target, Value::Null]),
        (true, _) => json!([plan.target]),
        (false, _) => json!([name]),
    };
    let params_str = encode_action_params(&params);
    sink.render(view! {
        <button
            class={ElementKind::REPEATER_ADD.default_classes()}
            type="button"
            data-livecell-click={action}
            data-livecell-params={&params_str}
        >
            {label}
        </button>
    });
}

/// 折叠开关只切 Alpine 局部状态，不发请求：展开与否是一次性 UI 状态。
pub(super) fn render_toggle_button(ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
    render_collection_toggle_button(
        ElementKind::REPEATER_TOGGLE.default_classes(),
        "sdui-repeater-toggle-item",
        ctx,
        sink,
    );
}
