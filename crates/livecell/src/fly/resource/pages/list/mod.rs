//! 列表页：表格加页头动作。查询状态全部在 URL 里，翻页、排序、筛选与整行链接因此可分享、可回退，换进程重挂后仍停在同一页。

mod events;
mod header_widgets;
mod presentation;
#[cfg(test)]
mod tests;
mod transfer;
mod trash;

use presentation::tree_defaults;

use super::runner_of;
use crate::fly::panel::PanelDefaults;
use crate::fly::resource::access::{authorize, authorize_bounded, settle_row};
use crate::fly::resource::feedback::notify_error;
use crate::fly::resource::procedures as slots;
use crate::fly::resource::{
    actions::ActionState, prepend_secret_reveal, records::ScopedRecords, ActionKind, OneTimeSecret,
    ResourceAccess, ResourceContract, ResourceError, ResourceOperation, ResourcePage,
    ResourceRoutes,
};
use crate::sdui::table::{FilterTabs, MemoryRecords, TableEvent, TableQuery, TableState};
use crate::sdui::ProcedureRunner;
use crate::sdui::{
    cell_text, ComponentEvent, EventCtx, Html, Language, LiveComponent, LiveResult, MountCtx,
    RenderCtx, SchemaRender, Style, Viewer,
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
    filter_options: serde_json::Map<String, serde_json::Value>,
    revealed_secret: Option<OneTimeSecret>,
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
        let effective = PanelDefaults::current().apply_to_table_query(base_defaults.clone());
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
            filter_options: serde_json::Map::new(),
            revealed_secret: None,
        }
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
        self.filter_options.clear();
        self.revealed_secret = None;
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
        let loaded = self.table.loaded_records();
        let mut missing_key_sample: Option<Vec<String>> = None;
        let rows: Vec<(String, R::Id)> = loaded
            .into_iter()
            .filter_map(|row| {
                let key = cell_text(row.value().get(R::key_field()));
                if key.is_empty() {
                    if missing_key_sample.is_none() {
                        missing_key_sample = Some(
                            row.value()
                                .as_object()
                                .map(|map| map.keys().cloned().collect())
                                .unwrap_or_default(),
                        );
                    }
                    return None;
                }
                key.parse::<R::Id>().ok().map(|id| (key, id))
            })
            .collect();
        if let Some(available_fields) = missing_key_sample {
            tracing::warn!(
                target: "kxed::livecell",
                resource = %R::label(),
                key_field = R::key_field(),
                ?available_fields,
                "Fly list record is missing key_field; row links and row actions will be hidden for affected rows"
            );
        }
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
            if !self.resource.supports_create() || !self.access.allows(ResourceOperation::Create) {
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
        let effective = PanelDefaults::current().apply_to_table_query(self.base_defaults.clone());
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
            let table = self.resource.table_for(&self.table);
            match table
                .load_async_filter_options(ctx.viewer(), &self.language)
                .await
            {
                Ok(options) => self.filter_options = options,
                Err(error) => self.reject(error),
            }
            if self.error.is_none() {
                self.refresh_header_widgets(ctx.viewer()).await;
                self.take_revealed_secret(ctx.viewer());
            }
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
        let body = prepend_secret_reveal(&ctx, self.revealed_secret.as_ref(), body);
        self.chrome().render(&ctx, body)
    }

    fn schema_state(&self) -> serde_json::Value {
        if self.filter_options.is_empty() {
            return serde_json::Value::Null;
        }
        serde_json::json!({ "$async_filter_options": self.filter_options })
    }

    fn styles(&self) -> Vec<Style> {
        ResourcePage::styles()
    }
}
