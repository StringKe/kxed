//! 列表页：表格加页头动作。查询状态全部在 URL 里，翻页、排序、筛选与整行链接
//! 因此可分享、可回退，换进程重挂后仍停在同一页。

use super::{ResourceContract, ResourcePage, ResourceRoutes, ACTION_DELETE};
use kxed_livecell_sdui::actions::{Action, DeleteAction, Link};
use kxed_livecell_sdui::schema::{ClosureCtx, Color};
use kxed_livecell_sdui::table::{SortDirection, Table, TableEvent, TableQuery, TableState};
use kxed_livecell_sdui::{
    cell_text, ComponentEvent, ComponentFuture, ComponentOperation, EventContext, Html,
    LiveComponent, MountContext, RenderContext, SchemaRender, Style,
};
use serde_json::Value;

/// 整行点击去哪里。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordTarget {
    Edit,
    View,
    /// 不给整行链接，行内动作仍然生效。
    None,
}

pub struct ListPage<R: ResourceContract> {
    resource: R,
    routes: ResourceRoutes,
    table: TableState,
    page: ResourcePage,
    record_target: RecordTarget,
    row_delete: bool,
}

impl<R: ResourceContract> ListPage<R> {
    /// 默认页头带一个指向新建页的链接，整行点击去编辑页，行内带删除动作。
    pub fn new(resource: R) -> Self {
        let routes = R::routes();
        let table = TableState::new(routes.key(), resource.records());
        let page = ResourcePage::new(R::plural_label())
            .title(R::plural_label())
            .action(
                Link::make(format!("New {}", R::label()), routes.create()).color(Color::Primary),
            );
        Self {
            resource,
            routes,
            table,
            page,
            record_target: RecordTarget::Edit,
            row_delete: true,
        }
    }

    /// 表格查询的初始值，必须在 mount 之前设好：URL 上的筛选值按它回解形状。
    pub fn defaults(mut self, defaults: TableQuery) -> Self {
        self.table = self.table.with_defaults(defaults);
        self
    }

    pub fn default_sort(mut self, column: impl Into<String>, direction: SortDirection) -> Self {
        self.table = self.table.default_sort(column, direction);
        self
    }

    /// 整份替换页头，默认的新建链接同时消失。
    pub fn page(mut self, page: ResourcePage) -> Self {
        self.page = page;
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

    fn table(&self) -> Table {
        let mut table = R::table(&self.table);
        if !matches!(self.record_target, RecordTarget::None) {
            let routes = self.routes.clone();
            let field = R::key_field();
            let target = self.record_target;
            table = table.record_url(move |ctx: &ClosureCtx<'_>| {
                let key = cell_text(ctx.get(field));
                match (key.is_empty(), target) {
                    (true, _) => String::new(),
                    (false, RecordTarget::View) => routes.view(&key),
                    (false, _) => routes.edit(&key),
                }
            });
        }
        if self.row_delete {
            table = table.row_actions([delete_action(R::key_field())]);
        }
        table
    }

    /// 删除一条记录，成功后重新取数。id 解析不出来时按未知事件报错，
    /// 因为那说明按钮参数与 `key_field` 已经对不上了。
    async fn delete(&mut self, params: &[Value], context: &mut EventContext<'_>) -> bool {
        let raw = params.first().map(|value| cell_text(Some(value)));
        let Some(id) = raw.and_then(|raw| raw.parse::<R::Id>().ok()) else {
            return false;
        };
        let outcome = self.resource.delete(&id).await;
        match outcome {
            Ok(()) => {
                self.table.load().await;
                context.notify("success", format!("{} deleted", R::label()));
            }
            Err(error) => context.notify(error.level(), error.message()),
        }
        true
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
            self.table.load().await;
            Ok(())
        })
    }

    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move {
            match self.table.handle_event(&event).await {
                // 查询变了就写回地址，浏览器回退与换进程重挂都能重建这一页。
                TableEvent::Reload => {
                    self.table.sync_url(context);
                    return Ok(());
                }
                TableEvent::Unchanged => return Ok(()),
                TableEvent::Ignored => {}
            }
            let ComponentOperation::Call { params, .. } = &event.operation else {
                return Ok(());
            };
            if event.target == ACTION_DELETE && self.delete(params, context).await {
                return Ok(());
            }
            Err(format!("unknown event {}", event.target))
        })
    }

    fn render(&self, context: RenderContext<'_>) -> Html {
        let body = context.render(self.table());
        self.page.render(&context, body)
    }

    fn styles(&self) -> Vec<Style> {
        ResourcePage::styles()
    }
}

/// 每行一个删除动作。key 带上主键：同一个动作在一页里出现多次，共用 key 会让各行的
/// 确认框共用同一份 modal 作用域。
fn delete_action(field: &'static str) -> Action {
    DeleteAction::named(ACTION_DELETE)
        .key(move |ctx: &ClosureCtx<'_>| format!("{ACTION_DELETE}:{}", cell_text(ctx.get(field))))
        .arguments_with(move |ctx: &ClosureCtx<'_>| vec![Value::from(cell_text(ctx.get(field)))])
}
