//! 视图构造项：树形与展开行、列设置、密度、固定表头与横向滚动、加载骨架与无权限态。

use super::Table;
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure};
use crate::sdui::table::query::TableDensity;
use crate::sdui::table::records::Record;
use crate::sdui::Html;
use serde_json::Value;
use std::sync::Arc;

/// 展开行的渲染闭包。`detail` 是 `RecordSource::detail` 在 mount 或 event 里预取的数据，闭包是同步的，嵌套子表用 `TableState::preloaded` 建状态，详情用 `Infolist` 直接渲染。
pub type ExpandRender = Arc<dyn Fn(&ExpandedRow<'_>) -> Html + Send + Sync>;

/// 展开区的求值材料。
pub struct ExpandedRow<'a> {
    pub ctx: ClosureCtx<'a>,
    pub record: &'a Record,
    pub detail: &'a Value,
}

pub(crate) struct TableView {
    pub expand: Option<ExpandRender>,
    pub expand_label: Closure<String>,
    pub collapse_label: Closure<String>,
    pub expand_all_label: Closure<String>,
    pub collapse_all_label: Closure<String>,
    pub tree_indent: String,
    pub density: TableDensity,
    pub density_select: bool,
    pub density_label: Closure<String>,
    pub density_labels: [Closure<String>; 3],
    pub reorderable_columns: bool,
    pub stack_narrow: bool,
    pub move_column_labels: (Closure<String>, Closure<String>),
    pub max_height: Option<String>,
    pub min_width: Option<String>,
    pub fixed_actions: Option<String>,
    pub skeleton_rows: u32,
    pub loading_label: Closure<String>,
    pub forbidden_heading: Closure<String>,
}

impl TableView {
    pub(super) fn new() -> Self {
        Self {
            expand: None,
            expand_label: crate::sdui::i18n::msg("sdui-table-expand-row"),
            collapse_label: crate::sdui::i18n::msg("sdui-table-collapse-row"),
            expand_all_label: crate::sdui::i18n::msg("sdui-table-expand-all"),
            collapse_all_label: crate::sdui::i18n::msg("sdui-table-collapse-all"),
            tree_indent: "1.25rem".to_string(),
            density: TableDensity::Middle,
            density_select: false,
            density_label: crate::sdui::i18n::msg("sdui-table-density"),
            density_labels: [
                crate::sdui::i18n::msg("sdui-table-density-large"),
                crate::sdui::i18n::msg("sdui-table-density-middle"),
                crate::sdui::i18n::msg("sdui-table-density-small"),
            ],
            reorderable_columns: false,
            stack_narrow: false,
            move_column_labels: (
                crate::sdui::i18n::msg("sdui-table-move-left"),
                crate::sdui::i18n::msg("sdui-table-move-right"),
            ),
            max_height: None,
            min_width: None,
            fixed_actions: None,
            skeleton_rows: 5,
            loading_label: crate::sdui::i18n::msg("sdui-loading"),
            forbidden_heading: crate::sdui::i18n::msg("sdui-table-forbidden"),
        }
    }
}

impl Table {
    /// 可展开行：每行前加一个展开按钮，展开区跨满整行。展开集合由服务端持有，写在 `$table.<表>.details`；展开时 `RecordSource::detail` 在 event 里预取数据，渲染闭包只读结果。
    pub fn expandable(
        mut self,
        render: impl Fn(&ExpandedRow<'_>) -> Html + Send + Sync + 'static,
    ) -> Self {
        self.view.expand = Some(Arc::new(render));
        self
    }

    pub fn expand_labels(
        mut self,
        expand: impl IntoClosure<String>,
        collapse: impl IntoClosure<String>,
    ) -> Self {
        self.view.expand_label = expand.into_closure();
        self.view.collapse_label = collapse.into_closure();
        self
    }

    pub fn expand_all_labels(
        mut self,
        expand: impl IntoClosure<String>,
        collapse: impl IntoClosure<String>,
    ) -> Self {
        self.view.expand_all_label = expand.into_closure();
        self.view.collapse_all_label = collapse.into_closure();
        self
    }

    /// 树形表格每一层的缩进，写成 CSS 长度。
    pub fn tree_indent(mut self, indent: impl Into<String>) -> Self {
        self.view.tree_indent = indent.into();
        self
    }

    /// 默认密度，缺省 `TableDensity::Middle`。用户在密度下拉里的选择写进 URL 的 `<表>_density`，优先于它。
    pub fn density(mut self, density: TableDensity) -> Self {
        self.view.density = density;
        self
    }

    /// 在工具条里放一个密度下拉：large、middle、small 三档。
    pub fn with_density_select(mut self) -> Self {
        self.view.density_select = true;
        self
    }

    pub fn density_labels(
        mut self,
        label: impl IntoClosure<String>,
        options: [Closure<String>; 3],
    ) -> Self {
        self.view.density_label = label.into_closure();
        self.view.density_labels = options;
        self
    }

    /// 列设置面板里给每列加上左移与右移按钮，顺序写进 URL 的 `<表>_order`。
    pub fn reorderable_columns(mut self) -> Self {
        self.view.reorderable_columns = true;
        self
    }

    pub fn move_column_labels(
        mut self,
        earlier: impl IntoClosure<String>,
        later: impl IntoClosure<String>,
    ) -> Self {
        self.view.move_column_labels = (earlier.into_closure(), later.into_closure());
        self
    }

    /// 窄屏（40rem 以下）每行排成一张卡片：第一个未被 `hidden_on_narrow` 收起的列做标题，其余列写成「列名 值」，行操作排在卡片底部。
    /// 手机上不必横向滚动就能读到每一列；表头在这个宽度下收起，排序在宽屏表头与列设置里操作。
    pub fn stacked_on_narrow(mut self) -> Self {
        self.view.stack_narrow = true;
        self
    }

    /// 固定表头：表格区域最高这么高，超出部分在区域内纵向滚动，表头贴在顶部。
    pub fn max_height(mut self, height: impl Into<String>) -> Self {
        self.view.max_height = Some(height.into());
        self
    }

    /// 横向滚动：表格至少这么宽，区域内横向滚动，固定列贴边并在滚动时显示阴影。
    pub fn scroll_x(mut self, min_width: impl Into<String>) -> Self {
        self.view.min_width = Some(min_width.into());
        self
    }

    /// 行动作列贴在右侧，`width` 是它的列宽，右侧固定列据此排在它的左边。
    pub fn fixed_actions(mut self, width: impl Into<String>) -> Self {
        self.view.fixed_actions = Some(width.into());
        self
    }

    /// 首屏尚未取回数据时渲染几行骨架。
    pub fn skeleton_rows(mut self, rows: u32) -> Self {
        self.view.skeleton_rows = rows.clamp(1, 20);
        self
    }

    pub fn loading_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.view.loading_label = label.into_closure();
        self
    }

    /// 无权限态的标题，说明文字取自 `RecordError::forbidden` 的文案。
    pub fn forbidden_heading(mut self, heading: impl IntoClosure<String>) -> Self {
        self.view.forbidden_heading = heading.into_closure();
        self
    }
}
