//! 详情页：按 URL 里的 id 取回记录，渲染成只读 Infolist。这一页不写状态，
//! 记录每次 mount 重新取回。

use crate::i18n;
use crate::resource::feedback::{back_link, failure_view, header_delete, notify_error};
use crate::resource::{
    access::authorize,
    actions::{ActionState, PageHeader},
    ResourceAccess, ResourceContract, ResourceError, ResourceOperation, ResourcePage,
    ResourceRoutes, ACTION_DELETE,
};
use kxed_livecell_sdui::actions::Link;
use kxed_livecell_sdui::{
    Color, ComponentEvent, ComponentFuture, ComponentOperation, EventContext, Html, LiveComponent,
    LiveError, Locale, MountContext, RenderContext, SchemaRender, Style, Text, Viewer,
};
use serde_json::Value;

pub struct ViewPage<R: ResourceContract> {
    resource: R,
    routes: ResourceRoutes,
    location: String,
    id: Option<R::Id>,
    record: Value,
    page: ResourcePage,
    edit_label: Text,
    auto_heading: bool,
    editable: bool,
    deletable: bool,
    access: ResourceAccess,
    actions: ActionState,
    error: Option<ResourceError>,
    locale: Locale,
}

impl<R: ResourceContract> ViewPage<R> {
    pub fn new(resource: R) -> Self {
        Self::with_routes(resource, R::routes())
    }

    /// 关联页面的编辑与删除跳转不能脱离当前父记录。
    pub fn with_routes(resource: R, routes: ResourceRoutes) -> Self {
        let heading = R::label();
        Self {
            location: routes.index(),
            resource,
            routes,
            id: None,
            record: Value::Null,
            page: ResourcePage::new(heading.clone()).title(heading),
            edit_label: Text::msg("fly-edit"),
            auto_heading: true,
            editable: true,
            deletable: false,
            access: ResourceAccess::none(),
            actions: ActionState::new(R::actions()),
            error: None,
            locale: Locale::en(),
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

    pub fn edit_label(mut self, label: impl Into<Text>) -> Self {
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

    /// 全部取数成功才替换状态，失败时当前记录、权限与动作保持原样，由调用方按错误种类处理。
    async fn load(&mut self, viewer: &Viewer, id: R::Id) -> Result<(), ResourceError> {
        let access = authorize(&self.resource, viewer, Some(&id), ResourceOperation::View).await?;
        let record = self.resource.find(viewer, &id).await?;
        self.actions
            .refresh(&self.resource, viewer, [id.to_string()], false)
            .await?;
        self.access = access;
        self.record = R::record_value(&record);
        self.id = Some(id);
        Ok(())
    }

    fn fail(&mut self, error: ResourceError) {
        self.access = ResourceAccess::none();
        self.record = Value::Null;
        self.actions.clear();
        self.error = Some(error);
    }

    async fn delete(&mut self, context: &mut EventContext<'_>) {
        if !self.deletable || !self.access.allows(ResourceOperation::Delete) {
            context.notify(
                "warning",
                i18n::text(&self.locale, "fly-operation-denied", &[]),
            );
            return;
        }
        let Some(id) = self.id.clone() else {
            return;
        };
        let outcome = self.resource.delete(context.viewer(), &id).await;
        match outcome {
            Ok(()) => {
                let deleted = i18n::text(
                    &self.locale,
                    "fly-deleted",
                    &[("resource", R::label().into())],
                );
                context.notify("success", deleted);
                context.navigate(self.routes.index());
            }
            Err(error) => notify_error(context, &self.locale, &error),
        }
    }

    fn chrome(&self) -> ResourcePage {
        let mut page = self.page.clone();
        if self.auto_heading {
            if !self.record.is_null() {
                page = page.heading(R::record_label(&self.record));
            } else if let Some(error) = &self.error {
                // 没有记录时不退回资源名：那正是列表页面包屑段用的文案，退回会和它相邻重复。
                page = page.heading(i18n::text(&self.locale, error.status_heading(), &[]));
            }
        }
        let Some(id) = &self.id else {
            return page;
        };
        if self.error.is_some() {
            return page;
        }
        let mut header = PageHeader::default();
        if self.editable && self.access.allows(ResourceOperation::Update) {
            header.primary = Some(
                Link::make(
                    i18n::label_closure(&self.edit_label),
                    self.routes.edit(&id.to_string()),
                )
                .color(Color::Primary),
            );
        }
        if self.deletable && self.access.allows(ResourceOperation::Delete) {
            header.delete = Some(header_delete(R::label()));
        }
        self.actions.page(page, Some(&id.to_string()), header)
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
        self.location = super::location(context);
        self.locale = context.locale().clone();
        self.actions.localize(&self.locale);
        Box::pin(async move {
            let loaded = match raw.and_then(|raw| raw.parse::<R::Id>().ok()) {
                Some(id) => self.load(context.viewer(), id).await,
                None => Err(super::missing_id(&self.locale)),
            };
            if let Err(error) = loaded {
                self.fail(error);
            }
            super::mount_outcome(context, self.error.as_ref())
        })
    }

    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move {
            if self.error.is_some() {
                return Ok(());
            }
            let authorized = match authorize(
                &self.resource,
                context.viewer(),
                self.id.as_ref(),
                ResourceOperation::View,
            )
            .await
            {
                Ok(access) => self
                    .actions
                    .refresh(
                        &self.resource,
                        context.viewer(),
                        self.id.iter().map(ToString::to_string),
                        false,
                    )
                    .await
                    .map(|()| access),
                Err(error) => Err(error),
            };
            match authorized {
                Ok(access) => self.access = access,
                // 权限查询暂时失败只拒绝本次事件，下一个事件重新授权。
                Err(error) if error.is_retryable() => {
                    notify_error(context, &self.locale, &error);
                    return Ok(());
                }
                Err(error) => {
                    self.fail(error);
                    return Ok(());
                }
            }
            if self.actions.apply(&event) {
                return Ok(());
            }
            let ComponentOperation::Call { .. } = &event.operation else {
                return Ok(());
            };
            if let Some(success) = self
                .actions
                .dispatch(&self.resource, &event, context, None)
                .await
            {
                let reload = match self.id.clone() {
                    Some(id) if success => self.load(context.viewer(), id).await,
                    _ => Ok(()),
                };
                match reload {
                    Ok(()) => {}
                    Err(error) if error.is_retryable() => {
                        notify_error(context, &self.locale, &error)
                    }
                    Err(error) => self.fail(error),
                }
                return Ok(());
            }
            if event.target != ACTION_DELETE {
                return Err(LiveError::not_found(format!(
                    "unknown event {}",
                    event.target
                )));
            }
            self.delete(context).await;
            Ok(())
        })
    }

    fn render(&self, context: RenderContext<'_>) -> Html {
        let body = match &self.error {
            Some(error) => {
                let back = back_link(R::plural_label(), self.routes.index());
                context.render(failure_view(error, Some(back), self.location.clone()))
            }
            None => context.render(R::infolist(&self.record)),
        };
        self.chrome().render(&context, body)
    }

    fn styles(&self) -> Vec<Style> {
        ResourcePage::styles()
    }
}
