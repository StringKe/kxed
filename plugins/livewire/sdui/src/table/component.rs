//! 表格组件：把 `TableState` 的当前一页写成 SDUI 组件。

use super::column::TableColumn;
use super::state::TableState;
use crate::schema::{
    field_api::component_asset_builders, Closure, ClosureCtx, IntoClosure, IntoSchema,
    SchemaComponent, SchemaSource,
};
use crate::{Assets, Html};

/// 一张表格。取数发生在组件的 `mount` 与 `event` 里，渲染只读已经取回的一页记录；
/// 排序与分页渲染成链接，是可分享、可回退、可粘贴的状态，换进程重挂时
/// `TableState::from_location` 从 URL 重建出同一页。
pub struct Table {
    pub(super) state: TableState,
    pub(super) columns: Vec<Box<dyn TableColumn>>,
    pub(super) caption: Option<Closure<String>>,
    pub(super) searchable: bool,
    pub(super) search_placeholder: Closure<String>,
    pub(super) search_debounce: u64,
    pub(super) toolbar: Option<SchemaSource>,
    pub(super) selectable: bool,
    pub(super) select_all_label: Closure<String>,
    pub(super) clear_selection_label: Closure<String>,
    pub(super) select_row_label: Closure<String>,
    pub(super) bulk_actions: Option<SchemaSource>,
    pub(super) row_actions: Option<SchemaSource>,
    pub(super) row_actions_label: Closure<String>,
    pub(super) empty_message: Closure<String>,
    pub(super) previous_label: Closure<String>,
    pub(super) next_label: Closure<String>,
    pub(super) pagination_label: Closure<String>,
    pub(super) assets: Assets,
}

impl Table {
    /// 按当前状态建表。`SchemaComponent` 要求 'static，这里因此克隆一份状态；
    /// 数据源是 `Arc`，克隆只复制当前这一页记录。
    pub fn make(state: &TableState) -> Self {
        Self {
            state: state.clone(),
            columns: Vec::new(),
            caption: None,
            searchable: false,
            search_placeholder: Closure::value("Search".to_string()),
            search_debounce: 300,
            toolbar: None,
            selectable: false,
            select_all_label: Closure::value("Select all".to_string()),
            clear_selection_label: Closure::value("Clear selection".to_string()),
            select_row_label: Closure::value("Select row".to_string()),
            bulk_actions: None,
            row_actions: None,
            row_actions_label: Closure::value("Actions".to_string()),
            empty_message: Closure::value("No records".to_string()),
            previous_label: Closure::value("Previous".to_string()),
            next_label: Closure::value("Next".to_string()),
            pagination_label: Closure::value("Pagination".to_string()),
            assets: Assets::default(),
        }
    }

    component_asset_builders!(assets);

    pub fn column(mut self, column: impl TableColumn) -> Self {
        self.columns.push(Box::new(column));
        self
    }

    pub fn columns<C>(mut self, columns: impl IntoIterator<Item = C>) -> Self
    where
        C: TableColumn,
    {
        self.columns.extend(
            columns
                .into_iter()
                .map(|column| Box::new(column) as Box<dyn TableColumn>),
        );
        self
    }

    /// 表格标题，渲染成 `<caption>`。
    pub fn caption(mut self, caption: impl IntoClosure<String>) -> Self {
        self.caption = Some(caption.into_closure());
        self
    }

    /// 在工具条里放一个搜索框，输入静默后回传到 `field:$table.<表>.search`。要让搜索词
    /// 同样进入 URL，在 `TableEvent::Reload` 之后调用 `TableState::sync_url`。
    pub fn searchable(mut self) -> Self {
        self.searchable = true;
        self
    }

    pub fn search_placeholder(mut self, placeholder: impl IntoClosure<String>) -> Self {
        self.search_placeholder = placeholder.into_closure();
        self
    }

    pub fn search_debounce(mut self, milliseconds: u64) -> Self {
        self.search_debounce = milliseconds;
        self
    }

    /// 工具条里的自定义控件，通常是筛选器。控件名用 `TableState::filter_path`
    /// 取，一条更新因此既写进 store 又落到查询的同一维筛选上。
    pub fn toolbar(mut self, schema: impl IntoSchema) -> Self {
        self.toolbar = Some(schema.into_schema());
        self
    }

    /// 每行加一个选择框，表头加整页选择按钮。选中集合是当前页 key 的数组，只活在
    /// field store 里，既不进 URL 也不改变查询，`MAX_PER_PAGE`（100）因此是选中上限。
    pub fn selectable(mut self) -> Self {
        self.selectable = true;
        self
    }

    pub fn select_all_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.select_all_label = label.into_closure();
        self
    }

    pub fn clear_selection_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.clear_selection_label = label.into_closure();
        self
    }

    pub fn select_row_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.select_row_label = label.into_closure();
        self
    }

    /// 选中非空时出现在工具条里的批量动作，同样复用 `Action` 与 `Button`。求值根是
    /// 合成记录 `{"selected": [...], "count": n}`，动作用闭包把选中的 key 写进参数。
    pub fn bulk_actions(mut self, schema: impl IntoSchema) -> Self {
        self.bulk_actions = Some(schema.into_schema());
        self
    }

    /// 每行末尾一列动作，直接复用 `Action` 与 `Button`。求值根是整条记录，
    /// `Button::arguments_with` 与 `Action::metadata` 都能按行取出主键。
    pub fn row_actions(mut self, schema: impl IntoSchema) -> Self {
        self.row_actions = Some(schema.into_schema());
        self
    }

    pub fn row_actions_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.row_actions_label = label.into_closure();
        self
    }

    pub fn empty_message(mut self, message: impl IntoClosure<String>) -> Self {
        self.empty_message = message.into_closure();
        self
    }

    pub fn pagination_labels(
        mut self,
        previous: impl IntoClosure<String>,
        next: impl IntoClosure<String>,
    ) -> Self {
        self.previous_label = previous.into_closure();
        self.next_label = next.into_closure();
        self
    }

    pub fn pagination_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.pagination_label = label.into_closure();
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, context: &ClosureCtx<'_>) -> Html {
        super::render::render(self, context)
    }
}

impl SchemaComponent for Table {
    fn render_schema(&self, context: &ClosureCtx<'_>) -> Html {
        self.render_with_context(context)
    }
}
