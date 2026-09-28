//! 列表页：表格加页头动作。查询状态全部在 URL 里，翻页、排序、筛选与整行链接
//! 因此可分享、可回退，换进程重挂后仍停在同一页。

mod presentation;

use presentation::tree_defaults;

use crate::resource::access::{authorize, authorize_bounded, settle_row};
use crate::resource::{
    actions::ActionState, page_message, records::ScopedRecords, ResourceAccess, ResourceContract,
    ResourceError, ResourceOperation, ResourcePage, ResourceRoutes, ACTION_DELETE,
};
use futures_util::FutureExt;
use kxed_livecell_sdui::table::{MemoryRecords, SortDirection, TableEvent, TableQuery, TableState};
use kxed_livecell_sdui::{
    cell_text, ComponentEvent, ComponentFuture, ComponentOperation, EventContext, Html,
    LiveComponent, MountContext, RenderContext, SchemaRender, Style, Viewer,
};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Arc;

/// 整行点击去哪里。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordTarget {
    Edit,
    View,
    /// 不给整行链接，行内动作仍然生效。
    None,
}

pub struct ListPage<R: ResourceContract> {
    resource: Arc<R>,
    routes: ResourceRoutes,
    table: TableState,
    page: ResourcePage,
    record_target: RecordTarget,
    row_delete: bool,
    create_link: bool,
    access: ResourceAccess,
    row_access: BTreeMap<String, ResourceAccess>,
    actions: ActionState,
    error: Option<ResourceError>,
}

impl<R: ResourceContract> ListPage<R> {
    /// 默认页头带一个指向新建页的链接，整行点击去编辑页，行内带删除动作。
    pub fn new(resource: R) -> Self {
        Self::with_routes(resource, R::routes())
    }

    /// 关联页面绑定父记录后的地址必须贯穿表格链接与后续导航。URL 与 wire 能驱动的查询维度
    /// 取自 `R::table` 声明的列与筛选器，未展示的字段不能被拿来筛选、搜索或排序。
    pub fn with_routes(resource: R, routes: ResourceRoutes) -> Self {
        let table = TableState::new(routes.key(), Arc::new(MemoryRecords::new([])))
            .with_defaults(tree_defaults::<R>(R::table_defaults()));
        let capabilities = R::table(&table).capabilities();
        let table = table.declare(capabilities);
        let page = ResourcePage::new(R::plural_label()).title(R::plural_label());
        Self {
            resource: Arc::new(resource),
            routes,
            table,
            page,
            record_target: RecordTarget::Edit,
            row_delete: true,
            create_link: true,
            access: ResourceAccess::none(),
            row_access: BTreeMap::new(),
            actions: ActionState::new(R::actions()),
            error: None,
        }
    }

    /// 表格查询的初始值，必须在 mount 之前设好：URL 上的筛选值按它回解形状。
    pub fn defaults(mut self, defaults: TableQuery) -> Self {
        self.table = self.table.with_defaults(tree_defaults::<R>(defaults));
        self
    }

    pub fn default_sort(mut self, column: impl Into<String>, direction: SortDirection) -> Self {
        self.table = self.table.default_sort(column, direction);
        self
    }

    /// 整份替换页头，默认的新建链接同时消失。
    pub fn page(mut self, page: ResourcePage) -> Self {
        self.page = page;
        self.create_link = false;
        self
    }

    pub fn heading(mut self, heading: impl Into<String>) -> Self {
        self.page = self.page.heading(heading);
        self
    }

    pub fn subheading(mut self, subheading: impl Into<String>) -> Self {
        self.page = self.page.subheading(subheading);
        self
    }

    pub fn record_target(mut self, target: RecordTarget) -> Self {
        self.record_target = target;
        self
    }

    /// 去掉默认的行内删除动作。
    pub fn without_row_delete(mut self) -> Self {
        self.row_delete = false;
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

    /// 删除一条记录，成功后重新取数。id 解析不出来时按未知事件报错，
    /// 因为那说明按钮参数与 `key_field` 已经对不上了。
    async fn delete(&mut self, params: &[Value], context: &mut EventContext<'_>) -> bool {
        let raw = params.first().map(|value| cell_text(Some(value)));
        let Some(id) = raw.and_then(|raw| raw.parse::<R::Id>().ok()) else {
            return false;
        };
        if !self.row_delete {
            context.notify("warning", "This operation is not allowed");
            return true;
        }
        let outcome = match authorize(
            self.resource.as_ref(),
            context.viewer(),
            Some(&id),
            ResourceOperation::Delete,
        )
        .await
        {
            Ok(_) => self.resource.delete(context.viewer(), &id).await,
            Err(error) => Err(error),
        };
        match outcome {
            Ok(()) => {
                self.table.load().await;
                context.notify("success", format!("{} deleted", R::label()));
            }
            Err(error) => context.notify(error.level(), error.message()),
        }
        true
    }

    fn reject(&mut self, error: ResourceError) {
        self.access = ResourceAccess::none();
        self.row_access.clear();
        self.actions.clear();
        self.table.set_source(Arc::new(MemoryRecords::new([])));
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
        {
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

    async fn authorize_rows(&mut self, viewer: &Viewer) -> Result<(), ResourceError> {
        // 取数失败由表格自己呈现：永久失败（如无效游标）已清空快照，页面保持可操作以便改查询；
        // 拒权只由 authorize_list 判定。
        let rows = self
            .table
            .loaded_records()
            .into_iter()
            .map(|row| {
                let key = cell_text(row.value().get(R::key_field()));
                let id = key
                    .parse::<R::Id>()
                    .map_err(|_| ResourceError::failed("Invalid record id"))?;
                Ok((key, id))
            })
            .collect::<Result<Vec<_>, ResourceError>>()?;
        let resource = self.resource.as_ref();
        let grants = authorize_bounded(rows.iter().map(|(_, id)| {
            FutureExt::map(resource.access(viewer, Some(id)), |decision| {
                settle_row(decision, ResourceAccess::none())
            })
        }))
        .await?;
        let row_access: BTreeMap<String, ResourceAccess> =
            rows.into_iter().map(|(key, _)| key).zip(grants).collect();
        self.actions
            .refresh_rows(self.resource.as_ref(), viewer, row_access.keys().cloned())
            .await?;
        self.row_access = row_access;
        Ok(())
    }

    async fn action(
        &mut self,
        event: &ComponentEvent,
        context: &mut EventContext<'_>,
    ) -> Result<(), String> {
        let selection = self.table.selection(context.field_store());
        if let Some(success) = self
            .actions
            .dispatch(
                self.resource.as_ref(),
                event,
                context,
                Some(selection.as_slice()),
            )
            .await
        {
            if success {
                self.table.load().await;
                self.table.clear_selection();
            }
            return Ok(());
        }
        match &event.operation {
            ComponentOperation::Call { params, .. }
                if event.target == ACTION_DELETE && self.delete(params, context).await =>
            {
                Ok(())
            }
            ComponentOperation::Call { .. } => Err(format!("unknown event {}", event.target)),
            _ => Ok(()),
        }
    }
}

impl<R: ResourceContract> LiveComponent for ListPage<R> {
    /// 文案与页头读同一份 `ResourcePage`，因此首屏 `<title>` 与 `<h1>` 不会各说各话。
    fn title(&self) -> Option<String> {
        self.page.document_title().map(str::to_string)
    }

    fn heading(&self) -> Option<String> {
        Some(self.page.current_heading().to_string())
    }

    fn subheading(&self) -> Option<String> {
        self.page.current_subheading().map(str::to_string)
    }

    fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        let path = context.path().to_string();
        let query = context.query().map(str::to_string);
        self.table.from_location(&path, query.as_deref());
        Box::pin(async move {
            match self.authorize_list(context.viewer()).await {
                Ok(true) => {}
                Ok(false) => return Ok(()),
                Err(error) => {
                    self.reject(error);
                    return Ok(());
                }
            }
            self.table.set_source(ScopedRecords::source(
                self.resource.clone(),
                context.viewer().clone(),
            ));
            self.table.load().await;
            if let Err(error) = self.authorize_rows(context.viewer()).await {
                self.reject(error);
            }
            Ok(())
        })
    }

    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move {
            match self.authorize_list(context.viewer()).await {
                Ok(true) => {}
                Ok(false) => return Ok(()),
                Err(error) => {
                    context.notify(error.level(), error.message());
                    return Ok(());
                }
            }
            let result = if self.actions.apply(&event) {
                Ok(())
            } else {
                match self.table.handle(&event, context).await {
                    // 查询变了就写回地址，浏览器回退与换进程重挂都能重建这一页；列显隐、列顺序与密度
                    // 不重新取数，但同样要进 URL。
                    TableEvent::Reload => {
                        self.table.sync_url(context);
                        Ok(())
                    }
                    TableEvent::Unchanged if !self.table.location_matches() => {
                        self.table.sync_url(context);
                        Ok(())
                    }
                    TableEvent::Unchanged => Ok(()),
                    TableEvent::Ignored => self.action(&event, context).await,
                }
            };
            match self.authorize_rows(context.viewer()).await {
                Ok(()) => {}
                Err(error) if error.is_retryable() => {
                    context.notify(error.level(), error.message())
                }
                Err(error) => self.reject(error),
            }
            result
        })
    }

    fn render(&self, context: RenderContext<'_>) -> Html {
        let body = match &self.error {
            Some(error) => page_message(error.message()),
            None => context.render(self.table()),
        };
        self.chrome().render(&context, body)
    }

    fn styles(&self) -> Vec<Style> {
        ResourcePage::styles()
    }
}
