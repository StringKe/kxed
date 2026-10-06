//! ActionBar：选中集合非空时出现的批量操作条，对应 Mantine ActionBar 与 Ant Design 表格的批量操作提示。
//! 它显示已选数量、全选当前页、清除选择与一组批量动作。选中集合由 Table、List 或产品自己的 field 持有，
//! 这里只读渲染期的集合；handler 执行批量动作时仍按应用时的集合，不按按钮参数里的 key。

mod render;

use crate::i18n::{msg, number_arg};
use crate::schema::{
    field_api::component_asset_builders, Closure, ClosureCtx, ElementKind, IntoClosure, IntoSchema,
    SchemaComponent, SchemaSource,
};
use crate::{Assets, Html};
use serde_json::Value;

pub const ACTION_BAR: ElementKind = ElementKind::new("kxed-action-bar");
pub const ACTION_BAR_COUNT: ElementKind = ElementKind::new("kxed-action-bar-count");
pub const ACTION_BAR_ACTIONS: ElementKind = ElementKind::new("kxed-action-bar-actions");

/// 操作条的位置。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ActionBarPosition {
    /// 内联在数据区上方，随内容滚动。
    #[default]
    Top,
    /// 贴在视口底边浮动，长列表滚到中段也能直接操作。
    Bottom,
}

impl ActionBarPosition {
    pub(crate) const fn class(self) -> &'static str {
        match self {
            Self::Top => "kxed-action-bar-top",
            Self::Bottom => "kxed-action-bar-bottom",
        }
    }
}

/// 操作条的界面文案，求值根与批量动作相同：`{"selected": [...], "count": n, "available": m}`，
/// 产品因此能按数量写出自己语言的复数形式。
pub struct ActionBarTexts {
    pub label: Closure<String>,
    pub selected: Closure<String>,
    pub clear: Closure<String>,
    pub select_all: Closure<String>,
}

impl Default for ActionBarTexts {
    fn default() -> Self {
        Self {
            label: msg("sdui-action-bar-label"),
            selected: Closure::new(|ctx| {
                ctx.sdui_with(
                    "sdui-action-bar-selected",
                    &[("count", number_arg(ctx.get("count")))],
                )
            }),
            clear: msg("sdui-clear-selection"),
            select_all: Closure::new(|ctx| {
                ctx.sdui_with(
                    "sdui-action-bar-select-all",
                    &[("count", number_arg(ctx.get("available")))],
                )
            }),
        }
    }
}

pub struct ActionBar {
    target: String,
    selected: Vec<String>,
    select_all: Option<(Value, usize)>,
    actions: Option<SchemaSource>,
    position: ActionBarPosition,
    texts: ActionBarTexts,
    assets: Assets,
}

impl ActionBar {
    /// `target` 是选中集合的 wire 目标（例如 `TableState::selected_target`），清除选择向它写空数组；
    /// `selected` 是渲染期已经过滤的 key。集合为空时整条不渲染。
    pub fn make(target: impl Into<String>, selected: Vec<String>) -> Self {
        Self {
            target: target.into(),
            selected,
            select_all: None,
            actions: None,
            position: ActionBarPosition::Top,
            texts: ActionBarTexts::default(),
            assets: Assets::default(),
        }
    }

    component_asset_builders!(assets);

    /// 「全选」按钮向 `target` 写入的值与可选总数。Table 写意图 `{"$page": true}`，List 写当前页 key 数组；
    /// 已选数达到 `available` 时按钮隐藏。范围只到当前已取回的记录，跨页全选不在合同内。
    pub fn select_all(mut self, value: impl Into<Value>, available: usize) -> Self {
        self.select_all = Some((value.into(), available));
        self
    }

    /// 批量动作，直接复用 `Action`、`Button` 与 `ActionGroup`，确认弹窗与危险色都在动作自己身上配置。
    pub fn actions(mut self, actions: impl IntoSchema) -> Self {
        self.actions = Some(actions.into_schema());
        self
    }

    pub(crate) fn with_actions(mut self, actions: Option<SchemaSource>) -> Self {
        self.actions = actions;
        self
    }

    pub fn position(mut self, position: ActionBarPosition) -> Self {
        self.position = position;
        self
    }

    /// 贴在视口底边浮动，等同 `position(ActionBarPosition::Bottom)`。
    pub fn sticky(self) -> Self {
        self.position(ActionBarPosition::Bottom)
    }

    pub fn texts(mut self, texts: ActionBarTexts) -> Self {
        self.texts = texts;
        self
    }

    /// 工具条的可访问名称，同页有多个操作条时要给出能区分它们的名字。
    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.texts.label = label.into_closure();
        self
    }

    pub fn selected_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.texts.selected = label.into_closure();
        self
    }

    pub fn clear_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.texts.clear = label.into_closure();
        self
    }

    pub fn select_all_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.texts.select_all = label.into_closure();
        self
    }

    pub fn render(&self) -> Html {
        render::render(self, &ClosureCtx::empty())
    }
}

impl SchemaComponent for ActionBar {
    fn render_schema(&self, context: &ClosureCtx<'_>) -> Html {
        render::render(self, context)
    }
}

pub(crate) fn action_bar_style() -> crate::Style {
    crate::style!(file: "assets/action-bar.css")
}
