//! 列表页：表格加页头动作。查询状态全部在 URL 里，翻页、排序、筛选与整行链接因此可分享、可回退，换进程重挂后仍停在同一页。

mod events;
mod header_widgets;
mod presentation;
#[cfg(test)]
mod tests;
mod transfer;
mod trash;

use presentation::{merge_panel_defaults, tree_defaults};

use super::runner_of;
use crate::fly::panel::PanelDefaults;
use crate::fly::resource::access::{authorize, authorize_bounded, settle_row};
use crate::fly::resource::feedback::notify_error;
use crate::fly::resource::procedures as slots;
use crate::fly::resource::{
    actions::ActionState, records::ScopedRecords, ActionKind, ResourceAccess, ResourceContract,
    ResourceError, ResourceOperation, ResourcePage, ResourceRoutes,
};
use crate::sdui::table::{
    FilterTabs, MemoryRecords, SortDirection, TableEvent, TableQuery, TableSort, TableState,
};
use crate::sdui::ProcedureRunner;
use crate::sdui::{
    cell_text, ComponentEvent, EventCtx, Html, Language, LiveComponent, LiveResult, MountCtx,
    RenderCtx, SchemaRender, Style, Text, Viewer,
};
use futures_util::FutureExt;
use std::collections::BTreeMap;
use std::sync::Arc;

/// 记录名称（整行链接）去哪里。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RecordTarget {
    /// 去编辑页，不能编辑时退到详情页；行内不重复放「编辑」。
    Edit,
    /// 缺省值：名称去详情页，能编辑的行在操作列里另有「编辑」；不能查看时退到编辑页。
    #[default]
    View,
    /// 不给整行链接，行内动作仍然生效。
    None,
}

pub struct ListPage<R: ResourceContract> {
    resource: Arc<R>,
    routes: ResourceRoutes,
    base_defaults: TableQuery,
    table: TableState,
    page: ResourcePage,
    default_title: bool,
    default_heading: bool,
    copy: super::PageCopy,
    record_target: RecordTarget,
    row_delete: bool,
    create_link: bool,
    access: ResourceAccess,
    row_access: BTreeMap<String, ResourceAccess>,
    actions: ActionState,
    error: Option<ResourceError>,
    account_url: Option<String>,
    /// 表格与页头在没有 ctx 的同步方法里按资源名的语言构造。
    language: Language,
    /// 地址带 `trashed=1` 时是回收站：取已删除的记录，行操作只有恢复。
    trash: bool,
    header_widgets: header_widgets::HeaderWidgetsState<R>,
    tabs: FilterTabs,
}

impl<R: ResourceContract> ListPage<R> {
    /// 默认页头带一个指向新建页的链接，名称去详情页，行内带编辑与删除动作。
    pub fn make(resource: R) -> Self {
        Self::with_routes(resource, R::routes())
    }

    /// 关联页面绑定父记录后的地址必须贯穿表格链接与后续导航。
    /// URL 与 wire 能驱动的查询维度取自 `R::table` 声明的列与筛选器，未展示的字段不能被拿来筛选、搜索或排序。
    pub fn with_routes(resource: R, routes: ResourceRoutes) -> Self {
        let base_defaults = tree_defaults::<R>(R::table_defaults());
        let effective = merge_panel_defaults(base_defaults.clone(), &PanelDefaults::current());
        let table = TableState::new(routes.key(), Arc::new(MemoryRecords::new([])))
            .with_defaults(effective);
        let capabilities = resource.table_for(&table).capabilities();
        let table = table.declare(capabilities);
        let page = ResourcePage::make(R::plural_label()).title(R::plural_label());
        Self {
            resource: Arc::new(resource),
            routes,
            base_defaults,
            table,
            page,
            default_title: true,
            default_heading: true,
            copy: Default::default(),
            record_target: RecordTarget::default(),
            row_delete: true,
            create_link: true,
            access: ResourceAccess::none(),
            row_access: BTreeMap::new(),
            actions: ActionState::for_list(R::actions()),
            error: None,
            account_url: None,
            language: Language::default(),
            trash: false,
            header_widgets: header_widgets::HeaderWidgetsState::default(),
            tabs: FilterTabs::new(),
        }
    }

    /// 表格查询的初始值，必须在 mount 之前设好：URL 上的筛选值按它回解形状。
    pub fn defaults(mut self, defaults: TableQuery) -> Self {
        self.base_defaults = tree_defaults::<R>(defaults);
        let effective = merge_panel_defaults(self.base_defaults.clone(), &PanelDefaults::current());
        self.table = self.table.with_defaults(effective);
        self
    }

    pub fn default_sort(mut self, column: impl Into<String>, direction: SortDirection) -> Self {
        let sort = TableSort::new(column, direction);
        self.base_defaults.set_sort(Some(sort.clone()));
        self.table = self.table.default_sort(sort.column(), sort.direction());
        self
    }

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

    pub fn resource(&self) -> &R {
        &self.resource
    }
    pub fn table_state(&self) -> &TableState {
        &self.table
    }
    pub fn document_title(&self) -> Option<&str> {
        self.page.document_title()
    }
    fn reject(&mut self, error: ResourceError) {
        self.access = ResourceAccess::none();
        self.row_access.clear();
        self.actions.clear();
        self.table.set_source(Arc::new(MemoryRecords::new([])));
        self.header_widgets.clear();
        self.error = Some(error);
    }

    /// 可重试失败原样交回调用方，不固定拒绝态；终局失败才清空页面。
    async fn authorize_list(&mut self, viewer: &Viewer) -> Result<bool, ResourceError> {
        if self.error.is_some() {
            return Ok(false);
        }
        match authorize(
            self.resource.as_ref(),
            viewer,
            None,
            ResourceOperation::List,
        )
        .await
        .and_then(|access| match self.trash {
            true => access.require(ResourceOperation::Restore),
            false => Ok(access),
        }) {
            Ok(access) => {
                self.access = access;
                Ok(true)
            }
            Err(error) if error.is_retryable() => Err(error),
            Err(error) => {
                self.reject(error);
                Ok(false)
            }
        }
    }

    async fn authorize_rows(
        &mut self,
        viewer: &Viewer,
        runner: Option<&dyn ProcedureRunner>,
    ) -> Result<(), ResourceError> {
        // 取数失败由表格自己呈现：永久失败（如无效游标）已清空快照，页面保持可操作以便改查询；
        // 拒权只由 authorize_list 判定。主键解析不了的行是数据缺陷，重试不会变好：只收回该行的权限与动作。
        let rows: Vec<(String, R::Id)> = self
            .table
            .loaded_records()
            .into_iter()
            .filter_map(|row| {
                let key = cell_text(row.value().get(R::key_field()));
                key.parse::<R::Id>().ok().map(|id| (key, id))
            })
            .collect();
        let resource = self.resource.as_ref();
        let page = slots::prefetch::<R>(rows.iter().map(|(key, _)| key.clone()).collect()).await?;
        let grants = slots::with_prefetch(page, async {
            authorize_bounded(rows.iter().map(|(_, id)| {
                FutureExt::map(resource.access(viewer, Some(id)), |decision| {
                    settle_row(decision, ResourceAccess::none())
                })
            }))
            .await
        })
        .await?;
        let row_access: BTreeMap<String, ResourceAccess> =
            rows.into_iter().map(|(key, _)| key).zip(grants).collect();
        if self.trash {
            self.actions.clear();
        } else {
            self.actions
                .refresh_rows(
                    self.resource.as_ref(),
                    viewer,
                    runner,
                    row_access.keys().cloned(),
                )
                .await?;
            if !self.access.allows(ResourceOperation::Create) {
                self.actions.withhold(ActionKind::Import);
            }
        }
        self.row_access = row_access;
        Ok(())
    }
}

impl<R: ResourceContract> LiveComponent for ListPage<R> {
    /// 文案与页头读同一份 `ResourcePage`，因此首屏 `<title>` 与 `<h1>` 不会各说各话。
    fn title(&self) -> Option<String> {
        self.page.document_title().map(str::to_string)
    }

    /// 记录不存在时首屏状态是真实的 404，同时让多标签页栏不收录这一页。
    fn status(&self) -> Option<u16> {
        self.error.as_ref().and_then(ResourceError::page_status)
    }

    fn heading(&self) -> Option<String> {
        Some(self.page.current_heading().to_string())
    }

    fn subheading(&self) -> Option<String> {
        self.page.current_subheading().map(str::to_string)
    }

    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        let effective = merge_panel_defaults(self.base_defaults.clone(), &PanelDefaults::current());
        self.table = self.table.clone().with_defaults(effective);
        self.init_tabs(ctx.viewer());
        let path = ctx.path().to_string();
        let query = ctx.query().map(str::to_string);
        self.table.read_location(&path, query.as_deref());
        self.language = ctx.language();
        self.trash = trash::requested(query.as_deref());
        let plural = match self.trash {
            true => self.trash_heading(),
            false => R::localized_plural_label(&self.language),
        };
        if self.default_title {
            self.page = self.page.clone().title(plural.clone());
        }
        if self.default_heading {
            self.page = self.page.clone().heading(plural);
        }
        self.page = self.copy.apply(self.page.clone(), &self.language);
        match self.authorize_list(ctx.viewer()).await {
            Ok(true) => {}
            Ok(false) => return Ok(()),
            Err(error) => {
                self.reject(error);
                return super::mount_outcome(ctx, self.error.as_ref());
            }
        }
        self.table.set_source(ScopedRecords::source(
            self.resource.clone(),
            ctx.viewer().clone(),
            self.trash,
        ));
        self.table.load().await;
        if let Err(error) = self
            .authorize_rows(ctx.viewer(), runner_of(ctx.procedures()))
            .await
        {
            self.reject(error);
        } else {
            self.refresh_header_widgets(ctx.viewer()).await;
        }
        super::mount_outcome(ctx, self.error.as_ref())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        match self.authorize_list(ctx.viewer()).await {
            Ok(true) => {}
            Ok(false) => return Ok(()),
            Err(error) => {
                notify_error(ctx, &error);
                return Ok(());
            }
        }
        let result = if !self.trash && self.actions.apply(&event) {
            Ok(())
        } else {
            match self.table.handle(&event, ctx).await {
                // 查询变了就写回地址，浏览器回退与换进程重挂都能重建这一页；列显隐、列顺序与密度不重新取数，但同样要进 URL。
                TableEvent::Reload => {
                    self.table.sync_url(ctx);
                    self.refresh_header_widgets(ctx.viewer()).await;
                    Ok(())
                }
                TableEvent::Unchanged if !self.table.matches_location() => {
                    self.table.sync_url(ctx);
                    Ok(())
                }
                TableEvent::Unchanged => Ok(()),
                TableEvent::Ignored => self.action(&event, ctx).await,
            }
        };
        match self
            .authorize_rows(ctx.viewer(), runner_of(ctx.procedures()))
            .await
        {
            Ok(()) => {}
            Err(error) if error.is_retryable() => notify_error(ctx, &error),
            Err(error) => self.reject(error),
        }
        result
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        let body = self.render_with_header_widgets(ctx, ctx.render(self.body()));
        self.chrome().render(&ctx, body)
    }

    fn styles(&self) -> Vec<Style> {
        ResourcePage::styles()
    }
}
