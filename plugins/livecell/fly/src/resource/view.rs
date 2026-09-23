//! 详情页：按 URL 里的 id 取回记录，渲染成只读 Infolist。这一页不写状态，
//! 记录每次 mount 重新取回。

use super::{
    page_message, ResourceContract, ResourceError, ResourcePage, ResourceRoutes, ACTION_DELETE,
};
use kxed_livecell_sdui::actions::{DeleteAction, Link};
use kxed_livecell_sdui::{
    ComponentEvent, ComponentFuture, ComponentOperation, EventContext, Html, LiveComponent,
    MountContext, RenderContext, SchemaRender, Style,
};
use serde_json::Value;

pub struct ViewPage<R: ResourceContract> {
    resource: R,
    routes: ResourceRoutes,
    id: Option<R::Id>,
    record: Value,
    page: ResourcePage,
    edit_label: String,
    auto_heading: bool,
    editable: bool,
    deletable: bool,
    error: Option<ResourceError>,
}

impl<R: ResourceContract> ViewPage<R> {
    pub fn new(resource: R) -> Self {
        let routes = R::routes();
        let heading = R::label();
        Self {
            resource,
            routes,
            id: None,
            record: Value::Null,
            page: ResourcePage::new(heading.clone()).title(heading),
            edit_label: "Edit".to_string(),
            auto_heading: true,
            editable: true,
            deletable: false,
            error: None,
        }
    }

    pub fn page(mut self, page: ResourcePage) -> Self {
        self.page = page;
        self.auto_heading = false;
        self
    }

    /// 固定标题。不设时标题就是 `ResourceContract::record_label`。
    pub fn heading(mut self, heading: impl Into<String>) -> Self {
        self.page = self.page.heading(heading);
        self.auto_heading = false;
        self
    }

    pub fn subheading(mut self, subheading: impl Into<String>) -> Self {
        self.page = self.page.subheading(subheading);
        self
    }

    pub fn edit_label(mut self, label: impl Into<String>) -> Self {
        self.edit_label = label.into();
        self
    }

    /// 去掉页头的编辑链接。
    pub fn without_edit(mut self) -> Self {
        self.editable = false;
        self
    }

    /// 页头加删除动作。详情页默认只读，删除要显式打开。
    pub fn deletable(mut self) -> Self {
        self.deletable = true;
        self
    }

    pub fn resource(&self) -> &R {
        &self.resource
    }

    pub fn record(&self) -> &Value {
        &self.record
    }

    pub fn document_title(&self) -> Option<&str> {
        self.page.document_title()
    }

    async fn load(&mut self, id: R::Id) {
        let found = self.resource.find(&id).await;
        match found {
            Ok(record) => {
                self.record = R::record_value(&record);
                self.id = Some(id);
            }
            Err(error) => self.error = Some(error),
        }
    }

    async fn delete(&mut self, context: &mut EventContext<'_>) {
        let Some(id) = self.id.clone() else {
            return;
        };
        let outcome = self.resource.delete(&id).await;
        match outcome {
            Ok(()) => {
                context.notify("success", format!("{} deleted", R::label()));
                context.navigate(self.routes.index());
            }
            Err(error) => context.notify(error.level(), error.message()),
        }
    }

    fn chrome(&self) -> ResourcePage {
        let mut page = self.page.clone();
        if self.auto_heading && !self.record.is_null() {
            page = page.heading(R::record_label(&self.record));
        }
        let Some(id) = &self.id else {
            return page;
        };
        if self.editable {
            page = page.action(Link::make(
                self.edit_label.clone(),
                self.routes.edit(&id.to_string()),
            ));
        }
        if self.deletable {
            page = page.action(DeleteAction::named(ACTION_DELETE));
        }
        page
    }
}

impl<R: ResourceContract> LiveComponent for ViewPage<R> {
    /// 文档标题固定在页面类型上，页头在取回记录后换成记录名，两者读同一条渲染路径。
    fn title(&self) -> Option<String> {
        self.page.document_title().map(str::to_string)
    }

    fn heading(&self) -> Option<String> {
        Some(self.chrome().current_heading().to_string())
    }

    fn subheading(&self) -> Option<String> {
        self.page.current_subheading().map(str::to_string)
    }

    fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        let raw = self.routes.id_of(context).map(str::to_string);
        Box::pin(async move {
            match raw.and_then(|raw| raw.parse::<R::Id>().ok()) {
                Some(id) => self.load(id).await,
                None => self.error = Some(ResourceError::not_found("Record id is missing")),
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
            let ComponentOperation::Call { .. } = &event.operation else {
                return Ok(());
            };
            if event.target != ACTION_DELETE {
                return Err(format!("unknown event {}", event.target));
            }
            self.delete(context).await;
            Ok(())
        })
    }

    fn render(&self, context: RenderContext<'_>) -> Html {
        let body = match &self.error {
            Some(error) => page_message(error.message()),
            None => context.render(R::infolist(&self.record)),
        };
        self.chrome().render(&context, body)
    }

    fn styles(&self) -> Vec<Style> {
        ResourcePage::styles()
    }
}
