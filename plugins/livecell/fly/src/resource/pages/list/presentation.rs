use super::{ListPage, RecordTarget};
use crate::i18n::{msg, msg_with};
use crate::resource::actions::{PageHeader, RowDelete};
use crate::resource::feedback::failure_view;
use crate::resource::{ResourceContract, ResourceOperation, ResourcePage};
use kxed_livecell_sdui::actions::Link;
use kxed_livecell_sdui::table::{LoadStatus, TableState};
use kxed_livecell_sdui::{
    cell_text, Closure, ClosureCtx, Color, EmptyState, MessageArg, Schema, StatusView, Table,
    TableQuery, ViewState,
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
    /// 页面主体的四种状态：终局失败换成结果页并给出回上一级的出路，首次使用换成空态，其余交给表格。
    /// 筛选后为空、读取失败与服务拒绝留在表格里，工具条和筛选仍可操作。
    pub(super) fn body(&self) -> StatusView {
        if let Some(error) = &self.error {
            return failure_view(
                error,
                self.back_link(),
                self.table.url_for(self.table.query()),
            );
        }
        if self.first_use() {
            return StatusView::make(ViewState::Empty).empty(self.empty_state());
        }
        StatusView::make(ViewState::Ready).content(Schema::new().component(self.table()))
    }

    /// 无权与终局失败的出口：上一级；列表就在根路径时去账户页，措辞与账户结论页的出口相同。
    fn back_link(&self) -> Option<Link> {
        match (self.routes.parent(), &self.account_url) {
            (Some(parent), _) => Some(Link::make(msg("fly-back-up"), parent)),
            (None, Some(url)) => Some(Link::make(msg("fly-account-return"), url.clone())),
            (None, None) => None,
        }
    }

    fn first_use(&self) -> bool {
        matches!(self.table.status(), LoadStatus::Ready)
            && self.table.records().is_empty()
            && self.table.query().pagination() == self.table.defaults().pagination()
            && !filtered(&self.table)
    }

    fn empty_state(&self) -> EmptyState {
        let plural = || {
            vec![(
                "resource",
                MessageArg::from(R::localized_plural_label(&self.language)),
            )]
        };
        let can_create = self.access.allows(ResourceOperation::Create);
        let description = if can_create {
            "fly-list-empty-description"
        } else {
            "fly-list-empty-readonly-description"
        };
        let empty = EmptyState::make()
            .title(msg_with("fly-list-empty-title", plural()))
            .description(msg_with(description, plural()));
        if self.create_link && can_create {
            return empty.actions([Link::make(self.create_label(), self.create_url())
                .color(Color::Primary)
                .button()]);
        }
        empty
    }

    pub(super) fn table(&self) -> Table {
        let mut table = R::table(&self.table);
        if !matches!(self.record_target, RecordTarget::None) {
            let routes = self.routes.clone();
            let list = self.list_url();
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
                    (false, RecordTarget::View) => {
                        routes.append_return_to(routes.view(&key), &list)
                    }
                    (false, _) => routes.append_return_to(routes.edit(&key), &list),
                }
            });
        }
        if filtered(&self.table) {
            let plural = vec![(
                "resource",
                MessageArg::from(R::localized_plural_label(&self.language)),
            )];
            table = table
                .empty_heading(msg_with("fly-list-no-match", plural))
                .empty_description(msg("fly-list-no-match-description"))
                .empty_actions([Link::make(
                    msg("fly-clear-filters"),
                    self.table.clear_all_filters_url(),
                )
                .button()]);
        }
        if let Some(back) = self.back_link() {
            table = table.forbidden_actions([back.button()]);
        }
        let delete = self.row_delete.then(|| {
            let access = self.row_access.clone();
            RowDelete::new(R::localized_label(&self.language), move |key: &str| {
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
            header.primary =
                Some(Link::make(self.create_label(), self.create_url()).color(Color::Primary));
        }
        self.actions.page(page, None, header)
    }

    /// 列表此刻的地址，带着筛选、排序与分页，进入子页时记作 `return_to`。
    fn list_url(&self) -> String {
        self.table.url_for(self.table.query())
    }

    fn create_url(&self) -> String {
        self.routes
            .append_return_to(self.routes.create(), &self.list_url())
    }

    fn create_label(&self) -> Closure<String> {
        msg_with(
            "fly-create-heading",
            vec![(
                "resource",
                MessageArg::from(R::localized_label(&self.language)),
            )],
        )
    }
}
