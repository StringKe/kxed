//! Section：分节容器，可紧凑、可选外观、可折叠。
//! - 纯视觉折叠用 `collapsible()` / `collapsed()`，折叠内容仍照常校验与提交；
//! - 业务条件可见用 `visible_when(Condition)`（整节）或 `body_visible_when(Condition)`（保留标题与操作区，仅收起正文与页脚），条件自动向子字段传播：隐藏即不校验不提交，除非子字段显式 `.saved(true)`。

mod render;

use super::builders::{
    layout_children_builders, layout_condition_builders, layout_visibility_builders,
};
use super::span::GridColumns;
use crate::sdui::Assets;
use crate::sdui::schema::{
    Closure, ColumnSpan, Condition, IntoClosure, IntoSchema, IntoSchemaSlot, Schema, SchemaNode,
    SchemaSlot, SchemaSource, Surface, field_api::component_asset_builders,
};

/// 分节折叠态在 field store 里的顶层命名空间。展开态是可回退的 UI 状态而不是字段值，独占一个顶层键才不会与产品字段撞名，也不会被字段的 dehydrate 带进提交面。
pub const SECTION_FIELD_ROOT: &str = "$section";

pub struct Section {
    pub(super) key: Option<Closure<String>>,
    pub(super) heading: Closure<String>,
    pub(super) show_heading: bool,
    pub(super) description: Option<Closure<String>>,
    pub(super) description_inline: bool,
    pub(super) collapsed: Closure<bool>,
    pub(super) collapsible: Closure<bool>,
    pub(super) compact: Closure<bool>,
    pub(super) surface: Closure<Surface>,
    pub(super) schema: SchemaSource,
    pub(super) children: Vec<SchemaNode>,
    pub(super) header: Option<SchemaSlot>,
    pub(super) header_actions: Option<SchemaSlot>,
    pub(super) footer: Option<SchemaSlot>,
    pub(super) body_visible_when: Option<Condition>,
    pub(super) visible: Closure<bool>,
    pub(super) visible_when: Option<Condition>,
    pub(super) columns: GridColumns,
    pub(super) span: ColumnSpan,
    pub(super) assets: Assets,
}

impl Section {
    pub fn make(heading: impl IntoClosure<String>) -> Self {
        Self {
            key: None,
            heading: heading.into_closure(),
            show_heading: true,
            description: None,
            description_inline: false,
            collapsed: Closure::value(false),
            collapsible: Closure::value(false),
            compact: Closure::value(false),
            surface: Closure::value(Surface::default()),
            schema: Schema::new().into_schema(),
            children: Vec::new(),
            header: None,
            header_actions: None,
            footer: None,
            body_visible_when: None,
            visible: Closure::value(true),
            visible_when: None,
            columns: GridColumns::default(),
            span: ColumnSpan::default(),
            assets: Assets::default(),
        }
    }

    component_asset_builders!(assets);
    crate::sdui::layouts::layout_span_builders!(span);
    crate::sdui::layouts::layout_columns_builders!(columns);

    /// 折叠态在 store 里的键。缺省时由标题规整而来，同页出现同名标题时用它区分开。
    pub fn key(mut self, key: impl IntoClosure<String>) -> Self {
        self.key = Some(key.into_closure());
        self
    }

    /// 说明默认收进标题后的问号，悬停或聚焦时显示；没有标题或可折叠的分节仍把说明写在标题下。
    pub fn description(mut self, description: impl IntoClosure<String>) -> Self {
        self.description = Some(description.into_closure());
        self
    }

    /// 说明照常写在标题下，例如概览卡片里需要一直看得见的补充。
    pub fn description_inline(mut self) -> Self {
        self.description_inline = true;
        self
    }

    /// 不渲染 `<h2>`，用于页签内容区里与页签同名的分节。`description`、`header` 与 `header_actions` 均为空时整个 header 一并省掉；
    /// 折叠态的 `<summary>` 是点击目标，必须有标题，因此 `collapsible` 或 `collapsed` 时本设置被忽略。
    /// 折叠状态键仍按标题生成。
    pub fn without_heading(mut self) -> Self {
        self.show_heading = false;
        self
    }

    /// 分节页眉自定义内容槽（排在标题行与说明之后，可放文本、组件、Action 或其组合）。
    pub fn header<M>(mut self, content: impl IntoSchemaSlot<M>) -> Self {
        self.header = Some(content.into_schema_slot());
        self
    }

    /// 标题右侧的操作区（如启用开关、快捷 Action 或元组组合），排在标题与问号之后，参与绑定、校验、提交与派生收集。
    /// 折叠分节的 `<summary>` 内不能放可交互控件，此时内容改排在正文最前面。
    pub fn header_actions<M>(mut self, content: impl IntoSchemaSlot<M>) -> Self {
        self.header_actions = Some(content.into_schema_slot());
        self
    }

    /// 分节页脚槽位（排在正文下方，可放文本、组件、Action 或其组合）；受 `body_visible_when` 与 `visible_when` 共同控制。
    pub fn footer<M>(mut self, content: impl IntoSchemaSlot<M>) -> Self {
        self.footer = Some(content.into_schema_slot());
        self
    }

    /// 正文与页脚的业务条件可见：条件为假时在浏览器端当帧隐藏（保留标题与 `header_actions`），
    /// 并自动向正文与页脚内的子字段传播条件——隐藏即不校验不提交，除非子字段显式 `.saved(true)`。
    pub fn body_visible_when(mut self, condition: Condition) -> Self {
        self.body_visible_when = Some(condition);
        self
    }

    /// `body_visible_when` 的反向糖。
    pub fn body_hidden_when(self, condition: Condition) -> Self {
        self.body_visible_when(condition.not())
    }

    /// 收紧内边距与行距，供密集排布的次级分节使用。
    pub fn compact(self) -> Self {
        self.compact_if(true)
    }

    pub fn compact_if(mut self, compact: impl IntoClosure<bool>) -> Self {
        self.compact = compact.into_closure();
        self
    }

    /// 容器外观，缺省 `Surface::Auto`：最外层是卡片，嵌在其他容器里是无边框分组。
    pub fn surface(mut self, surface: impl IntoClosure<Surface>) -> Self {
        self.surface = surface.into_closure();
        self
    }

    pub fn collapsible(self) -> Self {
        self.collapsible_if(true)
    }

    pub fn collapsible_if(mut self, collapsible: impl IntoClosure<bool>) -> Self {
        self.collapsible = collapsible.into_closure();
        self
    }

    /// 初始折叠。store 里已有该分节的展开态时以 store 为准，这里只是首次渲染的默认值。
    pub fn collapsed(self) -> Self {
        self.collapsed_if(true)
    }

    pub fn collapsed_if(mut self, collapsed: impl IntoClosure<bool>) -> Self {
        self.collapsed = collapsed.into_closure();
        self.collapsible = Closure::value(true);
        self
    }

    layout_children_builders!();
    layout_visibility_builders!();
    layout_condition_builders!();
}
