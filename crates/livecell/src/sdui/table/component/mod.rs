//! 表格组件：把 `TableState` 的当前一页写成 SDUI 组件。构造项按渲染区域分成工具栏、数据行、空态与分页四组，`Table` 自己只持有列与标题。

mod derived;
mod empty;
mod rows;
mod skeleton;
mod toolbar;
mod view;

pub(super) use empty::{TableEmpty, TablePagination};
pub(super) use rows::TableRows;
pub(super) use toolbar::TableToolbar;
pub(super) use view::TableView;
pub use view::{ExpandRender, ExpandedRow};

use super::column::{ColumnGroup, ColumnGroupMeta, PreparedColumn, TableColumn};
use super::query::TableCapabilities;
use super::records::{Record, RecordPage};
use super::state::TableState;
use super::wire::TableEdit;
use crate::sdui::schema::{
    Closure, ClosureCtx, IntoClosure, SchemaSlot, field_api::component_asset_builders,
};
use crate::sdui::{Assets, ComponentEvent, RenderOperation, RenderSink, Viewer};
use serde_json::Value;
use std::collections::BTreeMap;

/// 一张表格。取数发生在组件的 `mount` 与 `event` 里，渲染只读已经取回的一页记录；
/// 排序与分页渲染成链接，是可分享、可回退、可粘贴的状态，换进程重挂时 `TableState::read_location` 从 URL 重建出同一页。
pub struct Table {
    pub(super) state: TableState,
    pub(super) columns: Vec<Box<dyn TableColumn>>,
    pub(super) column_groups: Vec<ColumnGroupMeta>,
    pub(super) caption: Option<Closure<String>>,
    pub(super) header: Option<SchemaSlot>,
    pub(super) footer: Option<SchemaSlot>,
    pub(super) toolbar: TableToolbar,
    pub(super) rows: TableRows,
    pub(super) empty: TableEmpty,
    pub(super) pagination: TablePagination,
    pub(super) view: TableView,
    pub(super) assets: Assets,
}

impl Table {
    /// 按当前状态建表。`SchemaComponent` 要求 'static，这里因此克隆一份状态；
    /// 数据源是 `Arc`，克隆只复制当前这一页记录。
    pub fn make(state: &TableState) -> Self {
        Self {
            state: state.clone(),
            columns: Vec::new(),
            column_groups: Vec::new(),
            caption: None,
            header: None,
            footer: None,
            toolbar: TableToolbar::new(),
            rows: TableRows::new(),
            empty: TableEmpty::new(),
            pagination: TablePagination::new(),
            view: TableView::new(),
            assets: Assets::default(),
        }
    }

    /// 只读静态表：行在渲染时一次给定，作者不必持有 `TableState`，表格也不接任何事件。
    /// 行 key 取行序号；需要排序、分页或筛选时改用 `Table::make` 加数据源。
    pub fn static_rows(name: impl Into<String>, rows: impl IntoIterator<Item = Value>) -> Self {
        let records = rows
            .into_iter()
            .enumerate()
            .map(|(index, row)| Record::new(index.to_string(), row));
        let mut table = Self::make(&TableState::preloaded(name, RecordPage::new(records)));
        table.view.column_settings = Some(false);
        table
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

    /// 追加一组多级表头列：组内列按声明顺序加入表格，并在 `<thead>` 渲染为两级表头。
    pub fn column_group(mut self, group: ColumnGroup) -> Self {
        let (label, align, cols) = group.into_parts();
        let names = cols.iter().map(|col| col.column().name.clone()).collect();
        self.columns.extend(cols);
        self.column_groups.push(ColumnGroupMeta {
            label,
            align,
            columns: names,
        });
        self
    }

    /// 返回所有列声明接管的行动作名（按声明顺序去重）。
    pub fn claimed_action_names(&self) -> Vec<String> {
        let mut names = Vec::new();
        for column in &self.columns {
            for action in column.claimed_actions() {
                super::column::push_unique_action(&mut names, &action);
            }
        }
        names
    }

    /// 读取指定列声明的行内动作名。
    pub fn column_inline_action(&self, column: &str) -> Option<&str> {
        self.columns
            .iter()
            .filter(|col| col.column().name == column)
            .find_map(|col| col.inline_action())
    }

    /// 读取指定列声明的行内写操作 procedure 名。
    pub fn column_inline_procedure(&self, column: &str) -> Option<&'static str> {
        self.columns
            .iter()
            .filter(|col| col.column().name == column)
            .find_map(|col| col.inline_procedure())
    }

    /// 按筛选键或区间基名查找表格筛选栏与高级搜索中对应控件的显示名。
    pub(crate) fn filter_label_for_key(&self, key: &str, ctx: &ClosureCtx<'_>) -> Option<String> {
        if let Some(label) = self
            .toolbar
            .filters
            .iter()
            .find_map(|filter| filter.label_for_key(key, ctx))
        {
            return Some(label);
        }
        self.toolbar.advanced_search.as_ref().and_then(|search| {
            search
                .all_filters()
                .into_iter()
                .find_map(|filter| filter.label_for_key(key, ctx))
        })
    }

    /// 列出所有列及其行内动作与 procedure 绑定。
    pub fn inline_columns(&self) -> Vec<(&str, Option<&str>, Option<&'static str>)> {
        self.columns
            .iter()
            .map(|col| {
                (
                    col.column().name.as_str(),
                    col.inline_action(),
                    col.inline_procedure(),
                )
            })
            .collect()
    }

    /// 判断当前渲染/事件上下文下表格是否开启了行重排。
    pub fn is_reorderable(&self, ctx: &ClosureCtx<'_>) -> bool {
        self.rows.reorderable.get(ctx)
    }

    /// 表格标题，渲染成 `<caption>`。
    pub fn caption(mut self, caption: impl IntoClosure<String>) -> Self {
        self.caption = Some(caption.into_closure());
        self
    }

    /// 本表声明的查询能力：`sortable` 与 `searchable` 列、已登记筛选器的键、分组下拉的列与工具条搜索框，另带全部列名供列设置排序。
    /// 交给 `TableState::declare` 后，URL 与 wire 只能驱动这些维度。
    pub fn capabilities(&self) -> TableCapabilities {
        let columns = self.columns.iter().map(|column| column.column());
        let mut capabilities = TableCapabilities::new()
            .columns(columns.clone().map(|column| column.name.clone()))
            .sortable(
                columns
                    .clone()
                    .filter(|column| column.sortable)
                    .map(|column| column.sort_key().to_string()),
            )
            .searchable(
                columns
                    .filter(|column| column.searchable)
                    .map(|column| column.search_key().to_string()),
            )
            .filters(
                self.toolbar
                    .filters
                    .iter()
                    .flat_map(|filter| filter.keys())
                    .chain(self.toolbar.tabs.filter_keys()),
            )
            .tabs(
                self.toolbar
                    .tabs
                    .items()
                    .iter()
                    .map(|tab| tab.key().to_string()),
            )
            .groups(self.toolbar.groups.iter().map(|(column, _)| column.clone()));
        if self.toolbar.searchable {
            capabilities = capabilities.global_search();
        }
        for filter in &self.toolbar.filters {
            capabilities = capabilities.multi_filters(filter.multi_keys());
            let off_url = filter.off_url_keys();
            if !off_url.is_empty() {
                capabilities = capabilities.off_url_filters(off_url);
            }
            if let Some((group_id, option_keys)) = filter.composite_group() {
                capabilities = capabilities.composite_group(group_id, option_keys);
            }
        }
        if let Some(search) = &self.toolbar.advanced_search {
            capabilities = capabilities.merge(search.capabilities());
        }
        capabilities
    }

    /// 解出并复核一次行内编辑：列须是本表声明、`visible` 按表级上下文为真且接受该值的可编辑列，行须在当前页且 `disabled` 对该行求值为假，否则返回 None。浏览器的显隐与选项只是展示，不构成授权。
    pub fn edit(&self, ctx: &ClosureCtx<'_>, event: &ComponentEvent) -> Option<TableEdit> {
        let edit = self.state.parse_edit(event)?;
        let record = self.state.find_record(&edit.key)?;
        let row = ctx.for_record(record.value());
        let row_editable = self.rows.is_cell_editable(&edit.column, &row);
        if !row_editable {
            return None;
        }
        let field_root = self.state.field_root();
        let accepted = self
            .columns
            .iter()
            .filter(|column| {
                column.column().name == edit.column && column.column().visible.get(ctx)
            })
            .any(|column| {
                let cell = PreparedColumn::new(column.column(), row, record, &field_root)
                    .with_row_editable(row_editable);
                column.accepts_edit(&cell, &edit.value)
            });
        accepted.then_some(edit)
    }

    /// 这张表对 `viewer` 显示的列名，与渲染同一个判定与顺序：列的 `visible` 按表级上下文求值，再看列显隐与列顺序。
    /// 不经渲染的出口（例如导出）据此取列，URL 里的列选择因此选不出对这个 viewer 隐藏的列。
    pub fn visible_column_names(&self, viewer: &Viewer) -> Vec<String> {
        self.map_visible_columns(viewer, &Default::default(), |column, _| {
            column.column().name.clone()
        })
    }

    /// 按 [`Self::visible_column_names`] 的同一判定与顺序取每个可见列的一项声明。
    pub(crate) fn map_visible_columns<T>(
        &self,
        viewer: &Viewer,
        language: &crate::sdui::Language,
        map: impl Fn(&dyn TableColumn, &ClosureCtx<'_>) -> T,
    ) -> Vec<T> {
        let errors = BTreeMap::new();
        let state = Value::Object(serde_json::Map::new());
        let ctx = ClosureCtx::for_render(&errors, &state, viewer, RenderOperation::Direct, false)
            .with_language(language.locale(), language.catalog());
        super::render::visible_columns(self, &ctx)
            .into_iter()
            .map(|column| map(column, &ctx))
            .collect()
    }

    #[cfg(feature = "fly")]
    pub(crate) async fn load_async_filter_options(
        &self,
        viewer: &Viewer,
        query: &crate::sdui::table::TableQuery,
        page: &impl crate::sdui::PageLanguage,
        only_query_dependent: bool,
    ) -> Result<serde_json::Map<String, Value>, crate::fly::ResourceError> {
        let mut seen = std::collections::BTreeSet::new();
        let mut loaders = Vec::new();
        for (key, loader) in self
            .toolbar
            .filters
            .iter()
            .flat_map(|filter| filter.async_options_loaders())
            .chain(
                self.toolbar
                    .advanced_search
                    .iter()
                    .flat_map(|search| search.all_filters())
                    .flat_map(|filter| filter.async_options_loaders()),
            )
        {
            if only_query_dependent && !loader.depends_on_query() {
                continue;
            }
            if seen.insert(key.clone()) {
                loaders.push((key, loader));
            }
        }
        if loaders.is_empty() {
            return Ok(serde_json::Map::new());
        }
        let futures = loaders.into_iter().map(|(key, loader)| {
            let future = loader.call(viewer, query);
            async move { Ok::<_, crate::fly::ResourceError>((key, future.await?)) }
        });
        let resolved = futures_util::future::try_join_all(futures).await?;
        let errors = BTreeMap::new();
        let state = Value::Object(serde_json::Map::new());
        let ctx = ClosureCtx::for_render(&errors, &state, viewer, RenderOperation::Direct, false)
            .with_language(page.locale(), page.catalog());
        let mut cache = serde_json::Map::with_capacity(resolved.len());
        for (key, options) in resolved {
            let items = options
                .into_iter()
                .map(|option| {
                    serde_json::json!({
                        "value": option.value(),
                        "label": option.label_text(&ctx),
                    })
                })
                .collect();
            cache.insert(key, Value::Array(items));
        }
        Ok(cache)
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        super::render::render(self, ctx, sink);
    }
}

crate::sdui::schema::impl_schema_render!(Table);
