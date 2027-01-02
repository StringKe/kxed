//! Drawer：从视口一侧滑出的面板。开合写在 field store 的 `$drawer.<key>` 下而不是 Alpine 局部状态里，服务端可以在 event 中直接打开或关闭它，重挂与跨节点重挂后开合原样恢复。

mod render;
pub(crate) use render::{mark_open, write_state_input};
#[cfg(test)]
mod render_tests;

use super::{OverlaySize, state_key};
use crate::sdui::actions::chrome::ActionChrome;
use crate::sdui::schema::{
    Closure, ClosureCtx, IntoClosure, IntoSchema, IntoSchemaSlot, Schema, SchemaSlot, SchemaSource,
    field_api::component_asset_builders,
};
use crate::sdui::value::boolean_state;
use crate::sdui::{Assets, ComponentEvent, ComponentOperation, EventCtx, PreEscaped, RenderSink};
use serde_json::Value;

/// Drawer 开合在 field store 里的顶层命名空间。开合是 UI 状态，独占顶层键才不会与产品字段撞名，也不会被字段的 dehydrate 带进提交面。
pub const DRAWER_FIELD_ROOT: &str = "$drawer";

/// 一个 Drawer 开合状态的完整 field path，handler 用它读写开合。
pub fn drawer_field(key: &str) -> String {
    format!("{DRAWER_FIELD_ROOT}.{}", state_key(key, "drawer"))
}

/// 面板从哪一侧滑出。`Start` 与 `End` 跟随书写方向，RTL 页面不需要另配。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DrawerPlacement {
    Start,
    #[default]
    End,
    Top,
    Bottom,
}

impl DrawerPlacement {
    pub const fn token(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::End => "end",
            Self::Top => "top",
            Self::Bottom => "bottom",
        }
    }
}

/// 浏览器回传的一次开合。`key` 是规整后的 store 段，与 `drawer_field` 的末段一致。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DrawerToggle {
    pub key: String,
    pub open: bool,
}

impl DrawerToggle {
    /// 从 `field:$drawer.<key>` 更新里解出开合。live Drawer 的每次开合都会送到组件 `event`，handler 可以在打开时取数；认不出的事件返回 `None`，调用方原样放行。
    pub fn from_event(event: &ComponentEvent) -> Option<Self> {
        let path = event.target.strip_prefix("field:")?;
        let key = path.strip_prefix(DRAWER_FIELD_ROOT)?.strip_prefix('.')?;
        if key.is_empty() || key.contains('.') {
            return None;
        }
        let ComponentOperation::Update { value } = &event.operation else {
            return None;
        };
        Some(Self {
            key: key.to_string(),
            open: boolean_state(Some(value))?,
        })
    }

    /// 这次开合是否属于给定 key 的 Drawer。
    pub fn is(&self, key: &str) -> bool {
        self.key == state_key(key, "drawer")
    }
}

pub struct Drawer {
    pub(super) key: Closure<String>,
    pub(super) heading: Closure<String>,
    pub(super) icon: Option<Closure<PreEscaped<String>>>,
    pub(super) description: Option<Closure<String>>,
    pub(super) error: Option<String>,
    pub(super) placement: DrawerPlacement,
    pub(super) size: Closure<OverlaySize>,
    pub(super) schema: SchemaSource,
    pub(super) header_actions: Option<SchemaSlot>,
    pub(super) footer: Option<SchemaSlot>,
    pub(super) trigger: Option<ActionChrome>,
    pub(super) open: Closure<bool>,
    pub(super) state_path: Option<String>,
    pub(super) body_key: Option<String>,
    pub(super) live: bool,
    pub(super) modal: bool,
    pub(super) close_on_escape: Closure<bool>,
    pub(super) close_on_backdrop: Option<Closure<bool>>,
    pub(super) closable: bool,
    pub(super) close_label: Closure<String>,
    pub(super) close_after: Option<Closure<String>>,
    pub(super) assets: Assets,
}

impl Drawer {
    /// `key` 是本 Drawer 在页面上的唯一标识，同时是开合状态的 store 段。
    pub fn make(key: impl IntoClosure<String>) -> Self {
        Self {
            key: key.into_closure(),
            heading: Closure::value(String::new()),
            icon: None,
            description: None,
            error: None,
            placement: DrawerPlacement::default(),
            size: Closure::value(OverlaySize::default()),
            schema: Schema::new().into_schema(),
            header_actions: None,
            footer: None,
            trigger: None,
            open: Closure::value(false),
            state_path: None,
            body_key: None,
            live: false,
            modal: true,
            close_on_escape: Closure::value(true),
            close_on_backdrop: None,
            closable: true,
            close_label: crate::sdui::i18n::msg("sdui-close"),
            close_after: None,
            assets: Assets::default(),
        }
    }

    component_asset_builders!(assets);

    pub fn heading(mut self, heading: impl IntoClosure<String>) -> Self {
        self.heading = heading.into_closure();
        self
    }

    /// 标题左侧的图标。
    pub fn icon(mut self, icon: impl IntoClosure<PreEscaped<String>>) -> Self {
        self.icon = Some(icon.into_closure());
        self
    }

    pub fn description(mut self, description: impl IntoClosure<String>) -> Self {
        self.description = Some(description.into_closure());
        self
    }

    /// 面板顶部（标题栏下方、正文之外）的校验错误提示。
    pub(crate) fn error_banner(mut self, message: impl Into<String>) -> Self {
        self.error = Some(message.into());
        self
    }

    pub fn placement(mut self, placement: DrawerPlacement) -> Self {
        self.placement = placement;
        self
    }

    /// 面板在滑出方向上的尺寸，与 Modal 共用一套宽度阶梯；上下方向时它是高度。
    pub fn size(mut self, size: impl IntoClosure<OverlaySize>) -> Self {
        self.size = size.into_closure();
        self
    }

    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.schema = schema.into_schema();
        self
    }

    /// 标题栏右侧的附加操作区（位于关闭按钮前），接收任意 `SchemaSlot`。
    pub fn header_actions<M>(mut self, content: impl IntoSchemaSlot<M>) -> Self {
        self.header_actions = Some(content.into_schema_slot());
        self
    }

    /// 底部操作区，通常放提交与取消按钮，面板内容滚动时它保持可见。
    pub fn footer<M>(mut self, content: impl IntoSchemaSlot<M>) -> Self {
        self.footer = Some(content.into_schema_slot());
        self
    }

    /// 在 Drawer 旁边渲染一个打开它的按钮。
    pub fn trigger(self, label: impl IntoClosure<String>) -> Self {
        self.trigger_chrome(ActionChrome::new(label))
    }

    /// 完整定制触发按钮的外观、图标与授权。
    pub fn trigger_chrome(mut self, chrome: ActionChrome) -> Self {
        self.trigger = Some(chrome);
        self
    }

    /// store 里还没有开合记录时的默认开合，例如带查询参数进入页面就展开。
    pub fn open(mut self, open: impl IntoClosure<bool>) -> Self {
        self.open = open.into_closure();
        self
    }

    /// 开合改存到指定的 field path，不用 `$drawer.<key>`；动作弹窗的抽屉形态用它与居中弹窗共用一个开合字段。
    pub(crate) fn state_path(mut self, path: String) -> Self {
        self.state_path = Some(path);
        self
    }

    /// 正文元素的 morph 键，变了就整块换新节点，浏览器里没回传的输入随旧节点丢弃。
    pub(crate) fn body_key(mut self, key: String) -> Self {
        self.body_key = Some(key);
        self
    }

    pub(super) fn resolve_state_path(&self, ctx: &ClosureCtx<'_>) -> String {
        self.state_path
            .clone()
            .unwrap_or_else(|| drawer_field(&self.key.get(ctx)))
    }

    /// 每次开合立即回传服务端，组件 `event` 收到 `field:$drawer.<key>` 更新，可在打开时取数；不开启时开合暂存在浏览器，随下一次批次或重挂送达。
    pub fn live(mut self) -> Self {
        self.live = true;
        self
    }

    /// 非模态：没有遮罩与焦点陷阱，页面其余部分仍可操作。
    pub fn non_modal(mut self) -> Self {
        self.modal = false;
        self
    }

    /// 按 Escape 不关闭面板；默认按 Escape 关闭面板。
    pub fn without_close_on_escape(self) -> Self {
        self.without_close_on_escape_if(true)
    }

    pub fn without_close_on_escape_if(mut self, off: impl IntoClosure<bool>) -> Self {
        let off = off.into_closure();
        self.close_on_escape = Closure::new(move |ctx| !off.get(ctx));
        self
    }

    /// 显式允许点击遮罩关闭面板；未声明时含表单输入控件的抽屉默认 `false` 防误触，纯展示抽屉默认 `true`。
    pub fn close_on_backdrop(self) -> Self {
        self.close_on_backdrop_if(true)
    }

    pub fn close_on_backdrop_if(mut self, allow: impl IntoClosure<bool>) -> Self {
        self.close_on_backdrop = Some(allow.into_closure());
        self
    }

    /// 点击遮罩不关闭面板。
    pub fn without_close_on_backdrop(self) -> Self {
        self.without_close_on_backdrop_if(true)
    }

    pub fn without_close_on_backdrop_if(mut self, off: impl IntoClosure<bool>) -> Self {
        let off = off.into_closure();
        self.close_on_backdrop = Some(Closure::new(move |ctx| !off.get(ctx)));
        self
    }

    pub(super) fn resolve_backdrop_close(&self, ctx: &ClosureCtx<'_>, body_html: &str) -> bool {
        match &self.close_on_backdrop {
            Some(explicit) => explicit.get(ctx),
            None => !has_form_inputs(body_html),
        }
    }

    /// 去掉右上角关闭按钮。Escape 与遮罩仍按各自开关生效。
    pub fn without_close_button(mut self) -> Self {
        self.closable = false;
        self
    }

    pub fn close_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.close_label = label.into_closure();
        self
    }

    /// 指定动作成功完成（校验通过）后自动收起，Drawer 表单提交用它。失败时保持打开。
    pub fn close_after(mut self, action: impl IntoClosure<String>) -> Self {
        self.close_after = Some(action.into_closure());
        self
    }

    /// 本 Drawer 此刻是否打开：store 有记录时以 store 为准，否则取 `open` 的默认值。
    pub fn is_open(&self, ctx: &ClosureCtx<'_>) -> bool {
        boolean_state(ctx.get(&self.resolve_state_path(ctx))).unwrap_or_else(|| self.open.get(ctx))
    }

    /// 在 event 中打开指定 Drawer。写入随本次响应落进 field store，渲染与快照都看到它。
    pub fn open_in(ctx: &mut EventCtx<'_>, key: &str) {
        ctx.write_field(drawer_field(key), Value::Bool(true));
    }

    pub fn close_in(ctx: &mut EventCtx<'_>, key: &str) {
        ctx.write_field(drawer_field(key), Value::Bool(false));
    }

    pub fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        render::render(self, ctx, sink);
    }
}

crate::sdui::schema::impl_schema_render!(Drawer);

fn has_form_inputs(html: &str) -> bool {
    html.contains("<input")
        || html.contains("<textarea")
        || html.contains("<select")
        || html.contains("contenteditable=\"true\"")
}
