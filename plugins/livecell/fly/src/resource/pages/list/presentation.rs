use super::{ListPage, RecordTarget};
use crate::resource::actions::{PageHeader, RowDelete};
use crate::resource::feedback::failure_view;
use crate::resource::{ResourceContract, ResourceOperation, ResourcePage};
use kxed_livecell_sdui::actions::Link;
use kxed_livecell_sdui::table::{LoadStatus, TableState};
use kxed_livecell_sdui::{
    cell_text, ClosureCtx, Color, EmptyState, Schema, StatusView, Table, TableQuery, ViewState,
};

/// 树形 Resource 的父字段是服务端声明，随默认查询交给数据源，不经过 URL。
pub(super) fn tree_defaults<R: ResourceContract>(defaults: TableQuery) -> TableQuery {
    match R::tree_parent() {
        Some(parent) => defaults.with_tree(parent),
        None => defaults,
    }
}

/// 用户是否收窄了结果集。服务端默认筛选不算：那是 Resource 声明的列表范围。
fn filtered(state: &TableState) -> bool {
    let query = state.query();
    !query.search().is_empty()
        || query
            .column_searches()
            .values()
            .any(|term| !term.is_empty())
        || query.filters() != state.defaults().filters()
}

impl<R: ResourceContract> ListPage<R> {
    /// 页面主体的四种状态：终局失败换成结果页，首次使用换成空态，其余交给表格。
    /// 筛选后为空、读取失败与服务拒绝留在表格里，工具条和筛选仍可操作。
    pub(super) fn body(&self) -> StatusView {
        if let Some(error) = &self.error {
            return failure_view(error, None, self.table.url_for(self.table.query()));
        }
        if self.first_use() {
            return StatusView::make(ViewState::Empty).empty(self.empty_state());
        }
        StatusView::make(ViewState::Ready).content(Schema::new().component(self.table()))
    }

    fn first_use(&self) -> bool {
        matches!(self.table.status(), LoadStatus::Ready)
            && self.table.records().is_empty()
            && self.table.query().pagination() == self.table.defaults().pagination()
            && !filtered(&self.table)
    }

    fn empty_state(&self) -> EmptyState {
        let plural = R::plural_label();
        let empty = EmptyState::make()
            .title(format!("No {plural} yet"))
            .description(format!("{plural} appear here once they are added."));
        if self.create_link && self.access.allows(ResourceOperation::Create) {
            return empty.actions([Link::make(
                format!("New {}", R::label()),
                self.routes.create(),
            )]);
        }
        empty
    }

    pub(super) fn table(&self) -> Table {
        let mut table = R::table(&self.table);
        if !matches!(self.record_target, RecordTarget::None) {
            let routes = self.routes.clone();
            let field = R::key_field();
            let target = self.record_target;
            let access = self.row_access.clone();
            table = table.record_url(move |ctx: &ClosureCtx<'_>| {
                let key = cell_text(ctx.get(field));
                let operation = if target == RecordTarget::View {
                    ResourceOperation::View
                } else {
                    ResourceOperation::Update
                };
                if !access
                    .get(&key)
                    .is_some_and(|access| access.allows(operation))
                {
                    return String::new();
                }
                match (key.is_empty(), target) {
                    (true, _) => String::new(),
                    (false, RecordTarget::View) => routes.view(&key),
                    (false, _) => routes.edit(&key),
                }
            });
        }
        if filtered(&self.table) {
            table = table
                .empty_heading(format!("No matching {}", R::plural_label()))
                .empty_description("Change or clear the filters to see more results.")
                .empty_actions([Link::make(
                    "Clear filters",
                    self.table.clear_all_filters_url(),
                )]);
        }
        let delete = self.row_delete.then(|| {
            let access = self.row_access.clone();
            RowDelete::new(R::label(), move |key: &str| {
                access
                    .get(key)
                    .is_some_and(|access| access.allows(ResourceOperation::Delete))
            })
        });
        self.actions.table(table, R::key_field(), delete)
    }

    pub(super) fn chrome(&self) -> ResourcePage {
        let page = self.page.clone();
        if self.error.is_some() {
            return page;
        }
        let mut header = PageHeader::default();
        if self.create_link && self.access.allows(ResourceOperation::Create) {
            header.primary = Some(
                Link::make(format!("New {}", R::label()), self.routes.create())
                    .color(Color::Primary),
            );
        }
        self.actions.page(page, None, header)
    }
}
