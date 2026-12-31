use super::{ListPage, RecordTarget};
use crate::fly::i18n::msg;
use crate::fly::panel::PanelDefaults;
use crate::fly::resource::actions::{RowDelete, RowLink};
use crate::fly::resource::feedback::failure_view;
use crate::fly::resource::{ResourceContract, ResourceError, ResourceOperation};
use crate::sdui::actions::Link;
use crate::sdui::{
    Closure, ClosureCtx, IntoIcon, Schema, StatusView, Table, TableQuery, Text, ViewState,
    cell_text,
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

impl<R: ResourceContract> ListPage<R> {
    /// 逐块覆写列表页槽位（`header`/`actions`/`summary`/`content`/`sidebar`/`footer`），自动保留其余默认块与生命周期。
    pub fn slots<F>(mut self, f: F) -> Self
    where
        F: Fn(&crate::fly::resource::PageSlotCtx<'_>) -> crate::fly::resource::PageSlots
            + Send
            + Sync
            + 'static,
    {
        self.actions
            .merge_actions(crate::fly::resource::page_slots::probe_slot_actions(&f));
        self.slots = Some(std::sync::Arc::new(f));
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

    value_builders! {
        /// 表格标题带上的标题，也是表格的可访问名称。不写时是「全部」加资源名，传空串不显示标题；回收站与详情页内嵌的子表没有缺省标题，页头、页签或区块标题已经写明。
        table_heading(heading: impl Into<String>) => table_heading = Some(heading.into());
        /// 表格标题后的灰色标签，例如数据范围「最近 30 天」。表格没有标题时不显示。
        table_heading_badge(text: impl Into<String>) => table_heading_badge = Some(text.into());
        /// 表格标题前的图标，缺省为表格图标。表格没有标题时不显示。
        table_heading_icon(icon: impl IntoIcon) => table_heading_icon = Some(icon.into_icon());
        /// 报表页用：统计卡与图表跟着筛选重算时，把筛选行排到它们上方。缺省筛选与搜索在表格的灰底容器里。没有部件时不起作用。
        filters_above_widgets() => filters_above_widgets = true;
        record_target(target: RecordTarget) => record_target = target;
        /// 账户页地址。列表挂在根路径、没有上一级时，无权行与终局失败结果页的出口去这里；Panel 用 `AccountLinks::profile` 填它。
        account_url(url: impl Into<String>) => account_url = Some(url.into());
        /// 去掉默认的行内删除动作。
        without_row_delete() => row_delete = false;
    }

    /// 页面主体：终局失败换成结果页并给出回上一级的出路，其余交给表格。
    /// 没有数据、筛选后为空、读取失败与服务拒绝都留在表格里，页签、工具条、筛选与页头新建仍可操作。
    pub(super) fn body(&self, header_in_toolbar: bool) -> StatusView {
        if let Some(error) = &self.error {
            return failure_view(
                error,
                self.back_link(),
                self.table.url_for(self.table.query()),
                false,
            );
        }
        StatusView::make(ViewState::Ready)
            .content(Schema::new().component(self.table(header_in_toolbar)))
    }

    /// 无权与终局失败的出口：上一级；列表就在根路径时去账户页，措辞与账户结论页的出口相同。
    fn back_link(&self) -> Option<Link> {
        super::embedded::back_link(
            self.routes.parent(),
            self.account_url.as_deref(),
            self.embedded_namespace.as_deref(),
            !self.nested && self.embedded_namespace.is_none(),
        )
    }

    /// 关联页绑定父记录后挂的列表，上一级是父记录页而不是面板首页。
    pub(crate) fn nested(mut self) -> Self {
        self.nested = true;
        self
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

    /// 没有任何记录时表体的标题与说明，与筛选为空的「无匹配」分开。句子不代入资源名：复数标签是导航与标题用的名字（如「用户」「订单」），英文是复数（Users），放进句子读不通；页头已经写明是哪一页。
    fn no_records_copy(&self) -> (Closure<String>, Closure<String>) {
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
        (title, description)
    }

    fn table(&self, header_in_toolbar: bool) -> Table {
        let mut table = self
            .resource
            .table_for(&self.table)
            .default_name(self.page.current_heading())
            .stacked_on_narrow()
            .pagination_mode(R::pagination_mode())
            .filters_layout_or(PanelDefaults::current().current_filters_layout())
            .per_page_options_or([10, 25, 50, 100]);
        if let Some(heading) = &self.table_heading {
            table = table.heading(heading.as_str());
        } else if !self.trash && self.embedded_namespace.is_none() {
            table = table.heading(crate::fly::i18n::text(
                &self.language,
                "fly-list-table-heading",
                &[("resource", self.plural())],
            ));
        }
        // 详情页内嵌的子表没有页面标题，页签与筛选按独立表格排。
        if self.embedded_namespace.is_none() {
            table = table.page_layout(self.filters_above_widgets && self.has_header_widgets());
        }
        if let Some(icon) = self
            .table_heading_icon
            .clone()
            .or_else(R::table_heading_icon)
        {
            table = table.heading_icon(icon);
        }
        if let Some(badge) = &self.table_heading_badge {
            table = table.heading_badge(badge.as_str());
        }
        let actions = if header_in_toolbar {
            self.actions.embedded_toolbar(self.page_header())
        } else {
            self.actions.toolbar(&self.table)
        };
        if let Some(actions) = actions {
            table = table.toolbar_actions(actions);
        }
        if !self.tabs.is_empty() && !self.trash {
            table = table.filter_tabs(self.tabs.clone());
        }
        if self.trash {
            if let Some(back) = self.back_link() {
                table = table.forbidden_actions([back.variant_default()]);
            }
            return self.trash_table(table);
        }
        // 列全是可编辑列的表没有一列能承载整行链接，进详情走行尾的「查看」。
        let by_view_action = self.record_target == RecordTarget::View
            && R::should_show_view_row_action()
            && table.main_column().is_none();
        if self.record_target != RecordTarget::None && !by_view_action {
            let (routes, list, field, target, access, embedded) = (
                self.routes.clone(),
                self.list_url(),
                R::key_field(),
                self.record_target,
                self.row_access.clone(),
                self.embedded_namespace.clone(),
            );
            // 两个目标都按行授权退到另一个页面，只读 Resource 的记录因此仍能从列表点进去。
            let edits = self.record_target == RecordTarget::Edit;
            let skeleton = self.routes.skeletons().record(edits);
            let own = move |ctx: &ClosureCtx<'_>| {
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
            };
            table = table.record_url_over(own, skeleton);
        }
        if self.table.has_active_filters() {
            table = table
                .empty_heading(msg("fly-list-no-match"))
                .empty_description(msg("fly-list-no-match-description"))
                .empty_actions([Link::make(
                    msg("fly-clear-filters"),
                    self.attach_embedded_relation(self.table.clear_all_filters_url()),
                )
                .variant_default()]);
        } else {
            let (title, description) = self.no_records_copy();
            table = table.empty_heading(title).empty_description(description);
        }
        if let Some(back) = self.back_link() {
            table = table.forbidden_actions([back.variant_default()]);
        }
        let table = self.place_header_widgets(self.apply_inline_editability(table));
        // 本页没有一行能删时不带删除，没有其他行操作的只读列表因此不生成空的固定操作列。
        let deletable =
            self.resource.supports_delete() && self.any_row_allows(ResourceOperation::Delete);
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

    /// 本页有一行允许该操作。没有行时按资源级授权判，操作列的表头因此不随结果为空而消失、列宽不跳。
    fn any_row_allows(&self, operation: ResourceOperation) -> bool {
        if self.table.records().is_empty() {
            return self.access.allows(operation);
        }
        self.row_access
            .values()
            .any(|access| access.allows(operation))
    }

    /// 整行去详情页时，操作列给能编辑的行放「编辑」；名称本身去编辑页（或没有名称链接）时不重复。
    fn row_links(&self) -> Vec<RowLink> {
        if self.record_target != RecordTarget::View {
            return Vec::new();
        }
        let operation_url = |operation: ResourceOperation, edit: bool| {
            let any = self.any_row_allows(operation);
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
        let pages = self.routes.skeletons();
        // 整行已能点进详情，「查看」只在资源要求时出现。
        let view = R::should_show_view_row_action()
            .then(|| operation_url(ResourceOperation::View, false))
            .flatten()
            .map(|url| RowLink::view(pages.record(false), url));
        let edit = operation_url(ResourceOperation::Update, true)
            .map(|url| RowLink::edit(pages.record(true), url));
        view.into_iter().chain(edit).collect()
    }

    /// 列表此刻的地址，带着筛选、排序与分页，进入子页时记作 `return_to`。
    pub(super) fn list_url(&self) -> String {
        self.attach_embedded_relation(self.table.url_for(self.table.query()))
    }
}
