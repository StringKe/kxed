//! 列表页：表格加页头动作。查询状态全部在 URL 里，翻页、排序、筛选与整行链接因此可分享、可回退，换进程重挂后仍停在同一页。

mod auth;
mod embedded;
#[cfg(test)]
mod embedded_tests;
mod events;
mod header_widgets;
mod inline;
#[cfg(test)]
mod inline_tests;
mod presentation;
mod query;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_async_options;
#[cfg(test)]
mod tests_filter_ref;
mod transfer;
mod trash;

use super::runner_of;
use crate::fly::panel::PanelDefaults;
use crate::fly::resource::feedback::notify_error;
use crate::fly::resource::{
    actions::ActionState, records::ScopedRecords, render_secret_reveal, OneTimeSecret,
    ResourceAccess, ResourceContract, ResourceError, ResourcePage, ResourceRoutes,
};
use crate::sdui::table::{FilterTabs, MemoryRecords, TableEvent, TableQuery, TableState};
use crate::sdui::{
    ComponentEvent, EventCtx, Language, Lazy, LiveComponent, LiveResult, MountCtx, RenderCtx,
    RenderSsr, SchemaRender, Style,
};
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
    inline_grants: auth::InlineGrants,
    embedded_namespace: Option<String>,
    nested: bool,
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
        let base_defaults = query_defaults::<R>();
        let mut table = TableState::new(routes.key(), Arc::new(MemoryRecords::new([])))
            .with_defaults(base_defaults.clone());
        let capabilities = resource.table_for(&table).capabilities();
        presentation::log_undeclared_default_sorts::<R>(&base_defaults, &capabilities);
        let effective = PanelDefaults::current()
            .apply_to_table_query_for_capabilities(base_defaults.clone(), &capabilities);
        table.set_defaults(effective);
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
            inline_grants: auth::InlineGrants::default(),
            embedded_namespace: None,
            nested: false,
            actions: ActionState::for_list(R::actions())
                .with_row_inline_limit(R::row_inline_limit()),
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
}

fn query_defaults<R: ResourceContract>() -> TableQuery {
    presentation::tree_defaults::<R>(R::table_defaults())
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
        self.sync_panel_defaults();
        let path = ctx.path().to_string();
        let query = ctx.query().map(str::to_string);
        self.table
            .set_viewer_scope(crate::sdui::table::url::viewer_scope(ctx.viewer()));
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
        // 标签可能要查应用的库，放在授权之后；`?tab=` 要等标签登记后才能解码，所以重读地址。
        if let Err(error) = self.init_tabs(ctx.viewer()).await {
            self.reject(error);
            return super::mount_outcome(ctx, self.error.as_ref());
        }
        self.table.read_location(&path, query.as_deref());
        self.table.set_source(ScopedRecords::source(
            self.resource.clone(),
            ctx.viewer().clone(),
            self.trash,
        ));
        let viewer = ctx.viewer();
        let runner = runner_of(ctx.procedures());
        let table_def = self.resource.table_for(&self.table);
        let query = self.table.source_query();
        let missing_filter_ref = self.table.has_missing_filter_ref();
        let resource = self.resource.as_ref();
        let language = &self.language;
        let trash = self.trash;
        let access = &self.access;
        let table = &mut self.table;
        let actions = &mut self.actions;
        let row_access = &mut self.row_access;
        let inline_grants = &mut self.inline_grants;
        let header_widgets = &mut self.header_widgets;
        let load_and_auth = async {
            table.load().await;
            auth::authorize_loaded_rows(
                resource,
                table,
                actions,
                row_access,
                inline_grants,
                access,
                trash,
                viewer,
                runner,
            )
            .await
        };
        let load_filters = table_def.load_async_filter_options(viewer, &query, language, false);
        let load_widgets = async {
            if trash || missing_filter_ref {
                header_widgets.clear();
            } else {
                header_widgets.refresh(resource, viewer, &query).await;
            }
        };
        let (rows_res, filters_res, ()) = tokio::join!(load_and_auth, load_filters, load_widgets);
        match rows_res.and(filters_res) {
            Ok(options) => {
                self.filter_options = options;
                self.take_revealed_secret(viewer);
            }
            Err(error) => self.reject(error),
        }
        super::mount_outcome(ctx, self.error.as_ref())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        match self.authorize_list(ctx.viewer()).await {
            Ok(true) => {}
            Ok(false) => return Ok(()),
            Err(error) => {
                self.actions.keep_modal(&event, &error, ctx);
                notify_error(ctx, &error);
                return Ok(());
            }
        }
        let mut need_row_auth = true;
        let result = if !self.trash && self.actions.apply(&event, ctx.fields()) {
            need_row_auth = false;
            Ok(())
        } else {
            self.table
                .set_viewer_scope(crate::sdui::table::url::viewer_scope(ctx.viewer()));
            match self.table.handle(&event, ctx).await {
                // 查询变了就写回地址，浏览器回退与换进程重挂都能重建这一页；列显隐、列顺序与密度不重新取数，但同样要进 URL。
                TableEvent::Reload => {
                    self.sync_list_url(ctx);
                    self.refresh_header_widgets(ctx.viewer()).await;
                    let table_def = self.resource.table_for(&self.table);
                    let query = self.table.source_query();
                    match table_def
                        .load_async_filter_options(ctx.viewer(), &query, &self.language, true)
                        .await
                    {
                        Ok(updated) => self.filter_options.extend(updated),
                        Err(error) => notify_error(ctx, &error),
                    }
                    Ok(())
                }
                TableEvent::Unchanged if !self.table.matches_location() => {
                    self.sync_list_url(ctx);
                    need_row_auth = false;
                    Ok(())
                }
                TableEvent::Ignored if !self.passive_update(&event) => {
                    self.action(&event, ctx).await
                }
                // 查询没变，或只是抽屉开合这类不改行的字段回写：不必重新授权行。
                TableEvent::Unchanged | TableEvent::Ignored => {
                    need_row_auth = false;
                    Ok(())
                }
            }
        };
        if need_row_auth {
            match self
                .authorize_rows(ctx.viewer(), runner_of(ctx.procedures()))
                .await
            {
                Ok(()) => {}
                Err(error) if error.is_retryable() => notify_error(ctx, &error),
                Err(error) => self.reject(error),
            }
        }
        result
    }

    fn render<'a>(&'a self, ctx: RenderCtx<'a>) -> impl RenderSsr + 'a {
        use crate::fly::resource::hook_bridge;
        use crate::hooks::HookResourcePageKind;
        Lazy::new(move |sink| {
            let slug = hook_bridge::resource_slug::<R>();
            let kind = HookResourcePageKind::List;
            let ctx = match &self.error {
                Some(error) => hook_bridge::error_ctx(ctx, &slug, kind, error.page_status()),
                None => hook_bridge::resource_ctx(ctx, &slug, kind, None),
            };
            let body = Lazy::new(|s| {
                if self.error.is_some() {
                    hook_bridge::wrap_error_body(&ctx, || ctx.render(self.body()), s);
                    return;
                }
                render_secret_reveal(&ctx, self.revealed_secret.as_ref(), s);
                hook_bridge::render_list_body(
                    self.resource.as_ref(),
                    &ctx,
                    self.render_header_widgets(ctx),
                    || ctx.render(self.body()),
                    s,
                );
            });
            sink.render(self.chrome().render(ctx, body));
        })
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
