//! 条目标题与 `section_items` 标题带的声明：名称、圆点、状态、图标与右侧字段。

use super::{Repeater, RepeaterItem};
use crate::sdui::schema::{ClosureCtx, IntoClosure, IntoSchema};
use crate::sdui::{Color, Condition, PreEscaped};

impl Repeater {
    /// 每条 item 的标题。闭包在 item 作用域求值，因此能用 `ctx.get("name")` 读本条内容。
    /// 显式声明的 `RepeaterItem::label` 优先于它。
    pub fn item_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.item_label = Some(label.into_closure());
        self
    }

    /// 条目标题前的颜色圆点，只在竖排布局出现。与 `item_label` 一样在 item 作用域求值；
    /// 不是 `#hex` 或颜色名的取值不画圆点。
    pub fn item_color(mut self, color: impl IntoClosure<String>) -> Self {
        self.item_color = Some(color.into_closure());
        self
    }

    /// 条目标题行右侧、操作按钮之前的状态文字与语义色，只在竖排布局出现；空串不显示。
    pub fn item_status(mut self, status: impl IntoClosure<(String, Color)>) -> Self {
        self.item_status = Some(status.into_closure());
        self
    }

    /// 条目画成与 `Section` 相同的区块，只用于竖排布局；条目不再可折叠。
    pub fn section_items(mut self) -> Self {
        self.section_items = true;
        self.with_nested()
    }

    /// `section_items` 标题里名称前的图标，在 item 作用域求值。
    pub fn item_icon(mut self, icon: impl IntoClosure<PreEscaped<String>>) -> Self {
        self.item_icon = Some(icon.into_closure());
        self
    }

    /// `section_items` 标题带右侧的字段或组件。字段属于当前条目，与正文字段一样校验、提交、计入未保存。
    pub fn item_header(mut self, header: impl IntoSchema) -> Self {
        self.item_header = Some(header.into_schema());
        self.with_nested()
    }

    /// `section_items` 的正文条件，路径按条目作用域写。不成立时只剩标题带，
    /// 正文字段同 `Section::body_visible_when`：不校验、不提交，要保留取值的字段写 `.saved(true)`。
    pub fn item_body_visible_when(mut self, condition: Condition) -> Self {
        self.item_body_visible_when = Some(condition);
        self.with_nested()
    }

    pub(super) fn item_label_for(
        &self,
        item: &RepeaterItem,
        ctx: &ClosureCtx<'_>,
    ) -> Option<String> {
        item.label
            .as_ref()
            .or(self.item_label.as_ref())
            .map(|label| label.get(ctx))
            .filter(|text| !text.is_empty())
    }
}
