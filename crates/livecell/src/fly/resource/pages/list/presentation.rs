use super::{ListPage, RecordTarget};
use crate::fly::i18n::{msg, msg_with};
use crate::fly::panel::PanelDefaults;
use crate::fly::resource::actions::{PageHeader, RowDelete, RowLink};
use crate::fly::resource::feedback::failure_view;
use crate::fly::resource::{ResourceContract, ResourceError, ResourceOperation, ResourcePage};
use crate::sdui::actions::Link;
use crate::sdui::table::{LoadStatus, TableState};
use crate::sdui::{
    cell_text, Closure, ClosureCtx, Color, EmptyState, MessageArg, RouteSkeleton, Schema,
    StatusView, Table, TableQuery, Text, Variant, ViewState,
};

/// 树形父字段与分页模式是服务端声明，随默认查询交给数据源，不经过 URL。
pub(super) fn tree_defaults<R: ResourceContract>(defaults: TableQuery) -> TableQuery {
    let defaults = defaults.with_pagination_mode(R::pagination_mode());
    match R::tree_parent() {
        Some(parent) => defaults.with_tree(parent),
        None => defaults,
    }
}

/// 保留隐藏列 `table_defaults()` 的运行时兼容，同时在列未声明 `sortable()` 时记 debug 日志便于排查拼写或漏标。
pub(super) fn log_undeclared_default_sorts<R: ResourceContract>(
    defaults: &TableQuery,
    capabilities: &crate::sdui::table::TableCapabilities,
) {
    for sort in defaults.sorts() {
        if !capabilities.allows_sort(sort.column()) {
            tracing::debug!(
                target: "kxed::livecell",
                resource = %R::label(),
                column = %sort.column(),
                "table_defaults declares a sort column not marked sortable() on the table"
            );
        }
    }
}

/// 结果集是否被筛选收窄。`table_defaults` 里登记了 `TableFilter` 的默认筛选是用户可调的初始值，算作收窄，为空时留在表格里给清除筛选；没登记筛选器的默认筛选 URL 改不了，是 Resource 声明的列表范围，不算。
fn filtered(state: &TableState) -> bool {
    let query = state.query();
    let adjustable = |name: &String| state.capabilities().allows_filter(name);
    !query.search().is_empty()
        || query
            .column_searches()
            .values()
            .any(|term| !term.is_empty())
        || query.filters() != state.defaults().filters()
        || query.filters().keys().any(adjustable)
        || !query.conditions().is_empty()
}

impl<R: ResourceContract> ListPage<R> {
    /// 整份替换页头，默认的新建链接同时消失。
    pub fn page(mut self, page: ResourcePage) -> Self {
        self.page = page;
        self.create_link = false;
        self.default_title = false;
        self.default_heading = false;
        self
    }

    pub fn heading(mut self, heading: impl Into<Text>) -> Self {
        self.copy.heading = Some(heading.into());
        self.default_heading = false;
        self
    }

    pub fn subheading(mut self, subheading: impl Into<Text>) -> Self {
        self.copy.subheading = Some(subheading.into());
        self
    }

    pub fn record_target(mut self, target: RecordTarget) -> Self {
        self.record_target = target;
        self
    }

    /// 账户页地址。列表挂在根路径、没有上一级时，无权行与终局失败结果页的出口去这里；Panel 用 `AccountLinks::profile` 填它。
    pub fn account_url(mut self, url: impl Into<String>) -> Self {
        self.account_url = Some(url.into());
        self
    }

    /// 去掉默认的行内删除动作。
    pub fn without_row_delete(mut self) -> Self {
        self.row_delete = false;
        self
    }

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
        super::embedded::back_link(
            self.routes.parent(),
            self.account_url.as_deref(),
            self.embedded_namespace.as_deref(),
        )
    }

    /// 取不到标签时保留上一次的标签组，由调用方决定报错方式。
    pub(super) async fn init_tabs(
        &mut self,
        viewer: &crate::sdui::Viewer,
    ) -> Result<(), ResourceError> {
        self.tabs = self.resource.filter_tabs(viewer).await?;
        self.table.declare_tabs(&self.tabs);
        Ok(())
    }

    /// 回收站为空或停在非默认标签页时不是首次使用：保留表格与标签栏供用户切换。
    fn first_use(&self) -> bool {
        let on_non_default_tab = !self.tabs.is_empty()
            && self
                .table
                .query()
                .tab()
                .is_some_and(|key| Some(key) != self.tabs.default_key());
        !self.trash
            && !on_non_default_tab
            && matches!(self.table.status(), LoadStatus::Ready)
            && self.table.records().is_empty()
            && self.table.query().pagination() == self.table.defaults().pagination()
            && !filtered(&self.table)
    }

    /// 空态与无匹配的句子不代入资源名：复数标签是导航与标题用的名字（如「用户」「订单」），英文是复数（Users），放进句子读不通；页头已经写明是哪一页。
    fn empty_state(&self) -> EmptyState {
        let can_create =
            self.resource.supports_create() && self.access.allows(ResourceOperation::Create);
        let builtin = if can_create {
            "fly-list-empty-description"
        } else {
            "fly-list-empty-readonly-description"
        };
        let title = R::empty_heading(&self.language)
            .map_or_else(|| msg("fly-list-empty-title"), Closure::value);
        let description =
            R::empty_description(&self.language).map_or_else(|| msg(builtin), Closure::value);
        let empty = EmptyState::make().title(title).description(description);
        if self.create_link && can_create {
            return empty.actions([Link::make(self.create_label(), self.create_url())
                .color(Color::Primary)
                .skeleton(RouteSkeleton::Form)
                .button()]);
        }
        empty
    }

    pub(super) fn table(&self) -> Table {
        let mut table = self
            .resource
            .table_for(&self.table)
            .stacked_on_narrow()
            .pagination_mode(R::pagination_mode())
            .filters_layout_or(PanelDefaults::current().current_filters_layout())
            .per_page_options_or([10, 25, 50, 100]);
        if !self.tabs.is_empty() && !self.trash {
            table = table.filter_tabs(self.tabs.clone());
        }
        if self.trash {
            if let Some(back) = self.back_link() {
                table = table.forbidden_actions([back.variant_default()]);
            }
            return self.trash_table(table);
        }
        if !matches!(self.record_target, RecordTarget::None) {
            let (routes, list, field, target, access, embedded) = (
                self.routes.clone(),
                self.list_url(),
                R::key_field(),
                self.record_target,
                self.row_access.clone(),
                self.embedded_namespace.clone(),
            );
            // 两个目标都按行授权退到另一个页面，只读 Resource 的记录因此仍能从列表点进去。
            table = table.record_url(move |ctx: &ClosureCtx<'_>| {
                let key = cell_text(ctx.get(field));
                let Some(access) = access.get(&key).filter(|_| !key.is_empty()) else {
                    return String::new();
                };
                let page = match (
                    target,
                    access.allows(ResourceOperation::View),
                    access.allows(ResourceOperation::Update),
                ) {
                    (RecordTarget::Edit, _, true) | (RecordTarget::View, false, true) => {
                        routes.edit(&key)
                    }
                    (_, true, _) => routes.view(&key),
                    _ => return String::new(),
                };
                super::embedded::child_url(&routes, page, &list, embedded.as_deref())
            });
            table = table.record_skeleton(match self.record_target {
                RecordTarget::Edit => RouteSkeleton::Form,
                _ => RouteSkeleton::Detail,
            });
        }
        if filtered(&self.table) {
            table = table
                .empty_heading(msg("fly-list-no-match"))
                .empty_description(msg("fly-list-no-match-description"))
                .empty_actions([Link::make(
                    msg("fly-clear-filters"),
                    self.attach_embedded_relation(self.table.clear_all_filters_url()),
                )
                .variant_default()]);
        }
        if let Some(back) = self.back_link() {
            table = table.forbidden_actions([back.variant_default()]);
        }
        let table = self.apply_inline_editability(table);
        // 本页没有一行能删时不带删除，没有其他行操作的只读列表因此不生成空的固定操作列。
        let deletable = self.resource.supports_delete()
            && self
                .row_access
                .values()
                .any(|access| access.allows(ResourceOperation::Delete));
        let delete = (self.row_delete && deletable).then(|| {
            let access = self.row_access.clone();
            let recoverable = self.access.allows(ResourceOperation::Restore);
            RowDelete::new(
                R::localized_label(&self.language),
                recoverable,
                move |key: &str| {
                    access
                        .get(key)
                        .is_some_and(|access| access.allows(ResourceOperation::Delete))
                },
            )
            .method(self.delete_action_name())
        });
        self.actions.table(
            table,
            R::key_field(),
            R::row_links,
            self.row_links(),
            delete,
        )
    }

    /// 名称去详情页时，操作列里另有「查看」与能编辑的行的「编辑」，读者不必猜名称可点；
    /// 名称本身去编辑页（或没有名称链接）时不重复。
    fn row_links(&self) -> Vec<RowLink> {
        if self.record_target != RecordTarget::View {
            return Vec::new();
        }
        let operation_url = |operation: ResourceOperation, edit: bool| {
            let any = self
                .row_access
                .values()
                .any(|access| access.allows(operation));
            let (access, routes, list, embedded) = (
                self.row_access.clone(),
                self.routes.clone(),
                self.list_url(),
                self.embedded_namespace.clone(),
            );
            any.then_some(move |key: &str| {
                access
                    .get(key)
                    .filter(|access| access.allows(operation))
                    .map(|_| {
                        let page = if edit {
                            routes.edit(key)
                        } else {
                            routes.view(key)
                        };
                        super::embedded::child_url(&routes, page, &list, embedded.as_deref())
                    })
            })
        };
        let view = operation_url(ResourceOperation::View, false).map(|url| {
            if R::should_show_view_row_action() {
                RowLink::view_standalone(url)
            } else {
                RowLink::view(url)
            }
        });
        let edit = operation_url(ResourceOperation::Update, true).map(RowLink::edit);
        view.into_iter().chain(edit).collect()
    }

    pub(super) fn chrome(&self) -> ResourcePage {
        let mut page = self.page.clone();
        if self.embedded_namespace.is_some() {
            page = page.embedded();
        }
        if self.error.is_some() {
            return page;
        }
        let mut header = PageHeader {
            toggle: self.trash_toggle(),
            ..PageHeader::default()
        };
        // 首次使用时新建键只留在空态里，同一屏不出现两个相同的主操作；回收站里不新建。
        let creates = self.create_link
            && self.resource.supports_create()
            && self.access.allows(ResourceOperation::Create);
        if creates && !self.trash && !self.first_use() {
            header.primary = Some(
                Link::make(self.create_label(), self.create_url())
                    .variant(Variant::Filled)
                    .color(Color::Primary)
                    .skeleton(RouteSkeleton::Form),
            );
        }
        self.actions.page(page, None, header)
    }

    /// 列表此刻的地址，带着筛选、排序与分页，进入子页时记作 `return_to`。
    pub(super) fn list_url(&self) -> String {
        self.attach_embedded_relation(self.table.url_for(self.table.query()))
    }

    fn create_url(&self) -> String {
        super::embedded::child_url(
            &self.routes,
            self.routes.create(),
            &self.list_url(),
            self.embedded_namespace.as_deref(),
        )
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
