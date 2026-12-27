//! 数据行构造项：行选择、批量操作条、行动作、整行点击行为与拖拽重排。

use super::Table;
use crate::sdui::action_bar::{ActionBarPosition, ActionBarTexts};
use crate::sdui::i18n::number_arg;
use crate::sdui::schema::{
    Closure, ClosureCtx, IntoClosure, IntoSchema, Schema, SchemaComponent, SchemaSource,
};
use crate::sdui::table::column::RowActionBindings;
use crate::sdui::table::summary::SummaryRow;
use serde_json::Value;
use std::sync::{Arc, LazyLock};

pub(crate) type ColumnEditable = Arc<dyn Fn(&str, &ClosureCtx<'_>) -> bool + Send + Sync>;

pub(crate) struct TableRows {
    pub selectable: bool,
    /// 表头全选框与批量条全选键共用的覆盖值；`None` 时两处各取默认文案。
    pub select_all_label: Option<Closure<String>>,
    pub clear_selection_label: Closure<String>,
    pub select_row_label: Closure<String>,
    pub selected_count_label: Closure<String>,
    pub action_bar_label: Closure<String>,
    pub action_bar: ActionBarPosition,
    pub action_bar_without_close_button: Closure<bool>,
    pub action_bar_close_on_escape: Closure<bool>,
    pub bulk_actions: Option<SchemaSource>,
    pub actions: Option<SchemaSource>,
    pub actions_label: Closure<String>,
    pub record_url: Option<Closure<String>>,
    pub record_url_new_tab: bool,
    pub record_skeleton: Option<crate::sdui::RouteSkeleton>,
    pub record_skeleton_by: Option<Closure<crate::sdui::RouteSkeleton>>,
    pub record_action: Option<Closure<String>>,
    pub record_arguments: Option<Closure<Vec<Value>>>,
    pub reorderable: Closure<bool>,
    pub reorder_label: Closure<String>,
    pub move_up_label: Closure<String>,
    pub move_down_label: Closure<String>,
    pub added: Option<Closure<Vec<String>>>,
    pub summary_rows: Vec<SummaryRow>,
    pub row_editable: Option<Closure<bool>>,
    pub column_editable: Option<ColumnEditable>,
    pub row_action_bindings: Option<Arc<dyn RowActionBindings>>,
}

impl TableRows {
    pub(super) fn new() -> Self {
        static SELECTED_COUNT: LazyLock<Closure<String>> = LazyLock::new(|| {
            Closure::new(|ctx| {
                ctx.sdui_with(
                    "sdui-table-selected-page",
                    &[("count", number_arg(ctx.get("count")))],
                )
            })
        });
        static CLEAR_SELECTION: LazyLock<Closure<String>> =
            LazyLock::new(|| crate::sdui::i18n::msg("sdui-clear-selection"));
        static SELECT_ROW: LazyLock<Closure<String>> =
            LazyLock::new(|| crate::sdui::i18n::msg("sdui-table-select-row"));
        static ACTION_BAR_LABEL: LazyLock<Closure<String>> =
            LazyLock::new(|| ActionBarTexts::default().label);
        static ACTIONS: LazyLock<Closure<String>> =
            LazyLock::new(|| crate::sdui::i18n::msg("sdui-actions"));
        static REORDER: LazyLock<Closure<String>> =
            LazyLock::new(|| crate::sdui::i18n::msg("sdui-table-reorder-row"));
        static MOVE_UP: LazyLock<Closure<String>> =
            LazyLock::new(|| crate::sdui::i18n::msg("sdui-move-up"));
        static MOVE_DOWN: LazyLock<Closure<String>> =
            LazyLock::new(|| crate::sdui::i18n::msg("sdui-move-down"));
        Self {
            selectable: false,
            select_all_label: None,
            clear_selection_label: CLEAR_SELECTION.clone(),
            select_row_label: SELECT_ROW.clone(),
            selected_count_label: SELECTED_COUNT.clone(),
            action_bar_label: ACTION_BAR_LABEL.clone(),
            action_bar: ActionBarPosition::Bottom,
            action_bar_without_close_button: Closure::value(false),
            action_bar_close_on_escape: Closure::value(false),
            bulk_actions: None,
            actions: None,
            actions_label: ACTIONS.clone(),
            record_url: None,
            record_url_new_tab: false,
            record_skeleton: None,
            record_skeleton_by: None,
            record_action: None,
            record_arguments: None,
            reorderable: Closure::value(false),
            reorder_label: REORDER.clone(),
            move_up_label: MOVE_UP.clone(),
            move_down_label: MOVE_DOWN.clone(),
            added: None,
            summary_rows: Vec::new(),
            row_editable: None,
            column_editable: None,
            row_action_bindings: None,
        }
    }

    /// 统一的行/列级行内编辑判定，渲染与 `Table::edit` 复核共用。
    pub(crate) fn is_cell_editable(&self, column: &str, row_ctx: &ClosureCtx<'_>) -> bool {
        if self
            .row_editable
            .as_ref()
            .is_some_and(|editable| !editable.get(row_ctx))
        {
            return false;
        }
        if self
            .column_editable
            .as_ref()
            .is_some_and(|editable| !editable(column, row_ctx))
        {
            return false;
        }
        true
    }
}

impl Table {
    /// 每行加一个选择框，表头加整页选择按钮。选中集合是当前页 key 的数组，只活在 field store 里，既不进 URL 也不改变查询，`MAX_PER_PAGE`（100）因此是选中上限。
    /// 任何改变结果集的操作都会作废选中，除非状态上调用了 `keep_selection_on_reload`。
    pub fn selectable(mut self) -> Self {
        self.rows.selectable = true;
        self
    }

    /// 同时替换表头全选框与批量条全选键的文案；缺省分别是「全选本页」与「全选本页 n 项」。
    pub fn select_all_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.rows.select_all_label = Some(label.into_closure());
        self
    }

    pub fn clear_selection_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.rows.clear_selection_label = label.into_closure();
        self
    }

    pub fn select_row_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.rows.select_row_label = label.into_closure();
        self
    }

    /// 选中数的文案，求值根是 `{"selected": [...], "count": n, "available": m}`，缺省是「已选本页 n 项」。
    pub fn selected_count_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.rows.selected_count_label = label.into_closure();
        self
    }

    /// 批量操作条的可访问名称，缺省取 `sdui-action-bar-label`。
    pub fn action_bar_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.rows.action_bar_label = label.into_closure();
        self
    }

    /// 批量操作条浮在视口底部（缺省居中，也可靠行首或行尾）还是放在表格上方。放在上方时，勾选后整张表会下移一条的高度。
    pub fn action_bar_position(mut self, position: ActionBarPosition) -> Self {
        self.rows.action_bar = position;
        self
    }

    /// 去掉批量操作条行尾清除选择的关闭键。
    pub fn without_action_bar_close_button(self) -> Self {
        self.without_action_bar_close_button_if(true)
    }

    pub fn without_action_bar_close_button_if(mut self, without: impl IntoClosure<bool>) -> Self {
        self.rows.action_bar_without_close_button = without.into_closure();
        self
    }

    /// 按 Escape 清除选择并收起批量操作条。
    pub fn action_bar_close_on_escape(self) -> Self {
        self.action_bar_close_on_escape_if(true)
    }

    pub fn action_bar_close_on_escape_if(mut self, close: impl IntoClosure<bool>) -> Self {
        self.rows.action_bar_close_on_escape = close.into_closure();
        self
    }

    /// 选中非空时出现在 `ActionBar` 里的批量动作，同样复用 `Action` 与 `Button`。求值根是合成记录 `{"selected": [...], "count": n, "available": m}`，动作用闭包把选中的 key 写进参数。
    pub fn bulk_actions(mut self, schema: impl IntoSchema) -> Self {
        self.rows.bulk_actions = Some(schema.into_schema());
        self
    }

    /// 每行末尾一列动作，直接复用 `Action` 与 `Button`。求值根是整条记录，`Button::arguments` 与 `Action::metadata` 收闭包时都能按行取出主键。
    pub fn row_actions(mut self, schema: impl IntoSchema) -> Self {
        self.rows.actions = Some(schema.into_schema());
        self
    }

    /// 附加应用层动作时保留表格已经声明的动作。
    pub fn row_action(mut self, action: impl SchemaComponent) -> Self {
        append_action(&mut self.rows.actions, action);
        self
    }

    pub fn bulk_action(mut self, action: impl SchemaComponent) -> Self {
        append_action(&mut self.rows.bulk_actions, action);
        self
    }

    pub fn row_actions_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.rows.actions_label = label.into_closure();
        self
    }

    /// 整行点击跳转到这个地址。求值根是整条记录，地址走与列 `url` 相同的 scheme 白名单。
    /// 自带 `url` 的列与可编辑列不受影响。
    pub fn record_url(mut self, url: impl IntoClosure<String>) -> Self {
        self.rows.record_url = Some(url.into_closure());
        self
    }

    /// 点整行进入目标页时内容区的加载占位形状，不声明用通用页面形状。
    pub fn record_skeleton(mut self, skeleton: crate::sdui::RouteSkeleton) -> Self {
        self.rows.record_skeleton = Some(skeleton);
        self
    }

    /// 按行决定目标页的占位形状，求值根是整条记录；同一张表里有的行进编辑页、有的行只能看详情时用它，优先于 `record_skeleton`。
    pub fn record_skeleton_by(
        mut self,
        skeleton: impl Fn(&ClosureCtx<'_>) -> crate::sdui::RouteSkeleton + Send + Sync + 'static,
    ) -> Self {
        self.rows.record_skeleton_by = Some(Closure::new(skeleton));
        self
    }

    pub fn record_url_in_new_tab(mut self) -> Self {
        self.rows.record_url_new_tab = true;
        self
    }

    /// 整行点击触发一次 wire 动作。`record_url` 存在时优先走地址，因为能写成地址的行为要保持可分享、可回退。
    pub fn record_action(mut self, action: impl IntoClosure<String>) -> Self {
        self.rows.record_action = Some(action.into_closure());
        self
    }

    /// 整行动作的参数，默认是这一行的 key。求值根是整条记录。
    pub fn record_arguments(mut self, arguments: impl IntoClosure<Vec<Value>>) -> Self {
        self.rows.record_arguments = Some(arguments.into_closure());
        self
    }

    /// 允许拖拽重排。重排结果发到 `TableState::reorder_action`，产品在组件的 `event` 里用 `TableState::reorder` 解出新顺序并自行持久化。
    pub fn reorderable(self) -> Self {
        self.reorderable_if(true)
    }

    pub fn reorderable_if(mut self, reorderable: impl IntoClosure<bool>) -> Self {
        self.rows.reorderable = reorderable.into_closure();
        self
    }

    pub fn reorder_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.rows.reorder_label = label.into_closure();
        self
    }

    /// 键盘可达的上移与下移按钮文字，与拖拽走同一个 wire 目标。
    pub fn reorder_step_labels(
        mut self,
        up: impl IntoClosure<String>,
        down: impl IntoClosure<String>,
    ) -> Self {
        self.rows.move_up_label = up.into_closure();
        self.rows.move_down_label = down.into_closure();
        self
    }

    /// 刚新增的记录 key。这些行带 `data-livecell-added`，浏览器把主色 light 底淡出一次；
    /// 产品在新增成功的 event 里记下 key，下一次换页或筛选时清掉，重挂就不会再闪。
    pub fn added_rows(mut self, keys: impl IntoClosure<Vec<String>>) -> Self {
        self.rows.added = Some(keys.into_closure());
        self
    }

    /// 追加一行自定义合计行，支持服务端计算闭包（如加权 CPA、失败率）或静态数据行。
    pub fn summary_row(mut self, row: SummaryRow) -> Self {
        self.rows.summary_rows.push(row);
        self
    }

    pub fn summary_rows(mut self, rows: impl IntoIterator<Item = SummaryRow>) -> Self {
        self.rows.summary_rows.extend(rows);
        self
    }

    /// 行级行内编辑开关，求值根为当前行记录；与 `Table::edit` 服务端复核共用。
    pub fn row_editable_if(mut self, editable: impl IntoClosure<bool>) -> Self {
        self.rows.row_editable = Some(editable.into_closure());
        self
    }

    /// 按列名与行记录联合判定单元格是否允许行内编辑，渲染与 `Table::edit` 共用。
    pub fn column_editable_if(
        mut self,
        editable: impl Fn(&str, &ClosureCtx<'_>) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.rows.column_editable = Some(Arc::new(editable));
        self
    }

    /// 注入行动作绑定桥接，供行内动作列裁决权限与解析触发模式。
    pub fn with_row_action_bindings(mut self, bindings: Arc<dyn RowActionBindings>) -> Self {
        self.rows.row_action_bindings = Some(bindings);
        self
    }
}

fn append_action(source: &mut Option<SchemaSource>, action: impl SchemaComponent) {
    let previous = source.take();
    let extra = Schema::new().component(action);
    *source = Some(
        (move |ctx: &ClosureCtx<'_>| {
            let schema = previous
                .as_ref()
                .map_or_else(Schema::new, |source| source.get(ctx));
            schema.component(extra.clone())
        })
        .into_schema(),
    );
}
