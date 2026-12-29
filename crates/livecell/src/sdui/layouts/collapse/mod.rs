//! Collapse：一组可折叠面板。每个面板是原生 `<details>`，开合写进 field store 的 `$collapse.<组>.<面板>`，服务端据此渲染 `open`，morph 与重挂之后开合不丢。
//! 缺省单开，由两层保证互斥：浏览器的 `<details name>` 与服务端只认第一个展开项。

mod panel;
mod render;

pub use panel::CollapsePanel;

use super::builders::{layout_condition_builders, layout_visibility_builders};
use super::span::state_segment;
use crate::sdui::schema::{
    Closure, ClosureCtx, ColumnSpan, Condition, IntoClosure, Size, Surface,
    field_api::component_asset_builders,
};
use crate::sdui::{Assets, ComponentEvent, ComponentOperation};
use serde_json::Value;

/// 面板开合在 field store 里的顶层命名空间。它是 UI 状态，不进任何表单的提交面。
pub const COLLAPSE_FIELD_ROOT: &str = "$collapse";

/// 一次开合变化，供 `live` 模式的 handler 把开合写进产品自己的偏好存储。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CollapseChange {
    pub group: String,
    pub panel: String,
    pub open: bool,
}

pub(super) fn panel_path(group: &str, panel: &str) -> String {
    format!(
        "{COLLAPSE_FIELD_ROOT}.{group}.{}",
        state_segment(panel, "panel")
    )
}

pub struct Collapse {
    pub(super) name: String,
    pub(super) panels: Vec<CollapsePanel>,
    pub(super) multiple: bool,
    pub(super) surface: Closure<Surface>,
    pub(super) live: bool,
    pub(super) open: Closure<Vec<String>>,
    pub(super) size: Closure<Size>,
    pub(super) visible: Closure<bool>,
    pub(super) visible_when: Option<Condition>,
    pub(super) span: ColumnSpan,
    pub(super) assets: Assets,
}

impl Collapse {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            name: state_segment(&name.into(), "collapse"),
            panels: Vec::new(),
            multiple: false,
            surface: Closure::value(Surface::Plain),
            live: false,
            open: Closure::value(Vec::new()),
            size: Closure::value(Size::Sm),
            visible: Closure::value(true),
            visible_when: None,
            span: ColumnSpan::default(),
            assets: Assets::default(),
        }
    }

    component_asset_builders!(assets);
    crate::sdui::layouts::layout_span_builders!(span);
    layout_visibility_builders!();
    layout_condition_builders!();

    pub fn panel(mut self, panel: CollapsePanel) -> Self {
        self.panels.push(panel);
        self
    }

    pub fn panels(mut self, panels: impl IntoIterator<Item = CollapsePanel>) -> Self {
        self.panels.extend(panels);
        self
    }

    /// 允许同时展开多个面板；缺省同一时刻最多展开一个。
    pub fn multiple(mut self) -> Self {
        self.multiple = true;
        self
    }

    /// 外观：缺省 `Surface::Plain`（只有下边线），`Card`（外框加分隔线）、`Filled`（展开的面板铺底）、`Separated`（每个面板单独成块）。`Auto` 在最外层同 `Card`，嵌在其他容器里同 `Plain`。
    pub fn surface(mut self, surface: impl IntoClosure<Surface>) -> Self {
        self.surface = surface.into_closure();
        self
    }

    /// 每次开合立即发给服务端（`field:` 更新，组件 `event` 会收到），产品据此持久化偏好；缺省只用 `$set` 暂存，随下一次批次与重挂回到服务端，不单独产生请求。
    pub fn live(mut self) -> Self {
        self.live = true;
        self
    }

    /// store 里没有记录时默认展开哪些面板，通常来自产品保存的偏好。
    pub fn open(mut self, keys: impl IntoClosure<Vec<String>>) -> Self {
        self.open = keys.into_closure();
        self
    }

    /// 标题行与额外操作区的内边距和字号档位，缺省 `Sm`；面板正文不受影响。
    pub fn size(mut self, size: impl IntoClosure<Size>) -> Self {
        self.size = size.into_closure();
        self
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// 某个面板开合在 store 里的路径，形如 `$collapse.faq.billing`。Repeater、Builder 条目与弹窗里渲染的组在组名后多一段条目或弹窗作用域，不由这里给出。
    pub fn state_path(&self, panel: &str) -> String {
        panel_path(&self.name, panel)
    }

    /// 本次渲染的组段。每个条目与弹窗各成一组，互斥与开合互不影响；取条目身份，条目移位后开合仍跟着它。
    pub(super) fn group_in(&self, ctx: &ClosureCtx<'_>) -> String {
        match ctx.scope() {
            "" => self.name.clone(),
            scope => format!(
                "{}.{}",
                self.name,
                state_segment(&ctx.item_path(scope), "scope")
            ),
        }
    }

    /// 本次渲染展开的面板。单开时只保留一个，store 里明确展开的优先于默认展开；禁用面板忽略 store 里的取值。
    pub fn open_panels(&self, ctx: &ClosureCtx<'_>) -> Vec<String> {
        let defaults = self.open.get(ctx);
        let group = self.group_in(ctx);
        let mut open = Vec::new();
        let mut chosen = None;
        for panel in self.panels.iter().filter(|panel| panel.visible.get(ctx)) {
            let fallback = defaults
                .iter()
                .any(|key| state_segment(key, "panel") == panel.key);
            let stored = ctx
                .get(&panel_path(&group, &panel.key))
                .and_then(Value::as_bool)
                .filter(|_| !panel.disabled.get(ctx));
            if stored == Some(true) && chosen.is_none() {
                chosen = Some(panel.key.clone());
            }
            if stored.unwrap_or(fallback) {
                open.push(panel.key.clone());
            }
        }
        if !self.multiple {
            match chosen {
                Some(key) => open = vec![key],
                None => open.truncate(1),
            }
        }
        open
    }

    /// 把一条组件事件解回开合变化。目标不是本组面板或取值不是布尔时返回 `None`。
    pub fn change(&self, event: &ComponentEvent) -> Option<CollapseChange> {
        let ComponentOperation::Update { value } = &event.operation else {
            return None;
        };
        let prefix = format!("field:{COLLAPSE_FIELD_ROOT}.{}.", self.name);
        // 条目里的组多一段作用域，面板键总在末段且不含点号。
        let panel = event.target.strip_prefix(&prefix)?.rsplit('.').next()?;
        self.panels
            .iter()
            .find(|candidate| candidate.key == panel)?;
        Some(CollapseChange {
            group: self.name.clone(),
            panel: panel.to_string(),
            open: value.as_bool()?,
        })
    }
}
