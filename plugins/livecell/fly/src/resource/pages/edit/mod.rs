//! 编辑页：按 URL 里的 id 取回记录，填进表单，保存写回。记录在每次 mount 时重新取回，
//! 换进程重挂之后页面不依赖任何进程内残留。

mod submit;

use crate::i18n;
use crate::resource::feedback::{back_link, failure_view, header_delete, notify_error};
use crate::resource::{
    access::authorize,
    actions::{ActionState, PageHeader},
    ResourceAccess, ResourceContract, ResourceError, ResourceOperation, ResourcePage,
    ResourceRoutes, ACTION_DELETE, ACTION_SAVE,
};
use kxed_livecell_sdui::{render_form, Button, Color, FormState, Link, SchemaRender};
use kxed_livecell_sdui::{
    ComponentEvent, ComponentFuture, ComponentOperation, EventContext, Html, LiveComponent,
    LiveError, Locale, MessageArg, MountContext, MountReason, RenderContext, Style, Text, Viewer,
};
use serde_json::Value;

pub struct EditPage<R: ResourceContract> {
    resource: R,
    routes: ResourceRoutes,
    location: String,
    id: Option<R::Id>,
    record: Value,
    form: FormState,
    page: ResourcePage,
    submit_label: Text,
    cancel_label: Text,
    auto_heading: bool,
    deletable: bool,
    access: ResourceAccess,
    actions: ActionState,
    error: Option<ResourceError>,
    locale: Locale,
}

impl<R: ResourceContract> EditPage<R> {
    pub fn new(resource: R) -> Self {
        Self::with_routes(resource, R::routes())
    }

    /// 关联页面的记录参数与返回地址取自绑定后的路由。
    pub fn with_routes(resource: R, routes: ResourceRoutes) -> Self {
        let locale = Locale::en();
        let heading = Self::edit_heading(&locale, R::label());
        Self {
            location: routes.index(),
            resource,
            routes,
            id: None,
            record: Value::Null,
            form: FormState::new(),
            page: ResourcePage::new(heading.clone()).title(heading),
            submit_label: Text::msg("fly-save"),
            cancel_label: Text::msg("fly-cancel"),
            auto_heading: true,
            deletable: true,
            access: ResourceAccess::none(),
            actions: ActionState::new(R::actions()),
            error: None,
            locale,
        }
    }

    fn edit_heading(locale: &Locale, record: impl Into<MessageArg>) -> String {
        i18n::text(locale, "fly-edit-heading", &[("record", record.into())])
    }

    pub fn page(mut self, page: ResourcePage) -> Self {
        self.page = page;
        self.auto_heading = false;
        self
    }

    /// 固定标题。不设时标题按记录算：`Edit` 加 `ResourceContract::record_label`。
    pub fn heading(mut self, heading: impl Into<String>) -> Self {
        self.page = self.page.heading(heading);
        self.auto_heading = false;
        self
    }

    pub fn subheading(mut self, subheading: impl Into<String>) -> Self {
        self.page = self.page.subheading(subheading);
        self
    }

    pub fn submit_label(mut self, label: impl Into<Text>) -> Self {
        self.submit_label = label.into();
        self
    }

    pub fn cancel_label(mut self, label: impl Into<Text>) -> Self {
        self.cancel_label = label.into();
        self
    }

    /// 去掉页头的删除动作。
    pub fn without_delete(mut self) -> Self {
        self.deletable = false;
        self
    }

    pub fn resource(&self) -> &R {
        &self.resource
    }

    pub fn record(&self) -> &Value {
        &self.record
    }

    pub fn form_state(&self) -> &FormState {
        &self.form
    }

    pub fn document_title(&self) -> Option<&str> {
        self.page.document_title()
    }

    async fn load(&mut self, viewer: &Viewer, id: R::Id, reason: MountReason) {
        self.access =
            match authorize(&self.resource, viewer, Some(&id), ResourceOperation::Update).await {
                Ok(access) => access,
                Err(error) => {
                    self.error = Some(error);
                    return;
                }
            };
        let found = self.resource.find(viewer, &id).await;
        let value = match found {
            Ok(record) => R::record_value(&record),
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        let prepared = self.resource.mount_form(viewer, reason, value).await;
        match prepared {
            Ok(form) => {
                self.record = form.clone();
                self.form.fill(form);
                self.id = Some(id);
            }
            Err(error) => self.error = Some(error),
        }
        if self.error.is_none() {
            if let Err(error) = self
                .actions
                .refresh(
                    &self.resource,
                    viewer,
                    self.id.iter().map(ToString::to_string),
                    false,
                )
                .await
            {
                self.record = Value::Null;
                self.form = FormState::new();
                self.actions.clear();
                self.error = Some(error);
            }
        }
    }

    fn chrome(&self) -> ResourcePage {
        let mut page = self.page.clone();
        if self.auto_heading {
            if !self.record.is_null() {
                page = page.heading(Self::edit_heading(
                    &self.locale,
                    R::record_label(&self.record),
                ));
            } else if let Some(error) = &self.error {
                // 没有记录时不退回资源名：那正是列表页面包屑段用的文案，退回会和它相邻重复。
                page = page.heading(i18n::text(&self.locale, error.status_heading(), &[]));
            }
        }
        if self.error.is_some() {
            return page;
        }
        let mut header = PageHeader::default();
        if self.deletable && self.id.is_some() && self.access.allows(ResourceOperation::Delete) {
            header.delete = Some(header_delete(R::label()));
        }
        self.actions.page(
            page,
            self.id.as_ref().map(ToString::to_string).as_deref(),
            header,
        )
    }
}

impl<R: ResourceContract> LiveComponent for EditPage<R> {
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

    /// 每次 mount 都重新取回记录：Initial、Navigate 与 Remount 都不依赖上一个进程的内存。
    fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        let reason = context.reason();
        let raw = self.routes.id_of(context).map(str::to_string);
        self.location = super::location(context);
        self.locale = context.locale().clone();
        self.actions.localize(&self.locale);
        if self.auto_heading {
            let heading = Self::edit_heading(&self.locale, R::label());
            self.page = self.page.clone().heading(heading.clone()).title(heading);
        }
        Box::pin(async move {
            match raw.and_then(|raw| raw.parse::<R::Id>().ok()) {
                Some(id) => self.load(context.viewer(), id, reason).await,
                None => self.error = Some(super::missing_id(&self.locale)),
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
                ResourceOperation::Update,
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
                // 权限查询暂时失败只拒绝本次事件，表单保留，下一个事件重新授权。
                Err(error) if error.is_retryable() => {
                    notify_error(context, &self.locale, &error);
                    return Ok(());
                }
                Err(error) => {
                    self.access = ResourceAccess::none();
                    self.record = Value::Null;
                    self.form = FormState::new();
                    self.actions.clear();
                    self.error = Some(error);
                    return Ok(());
                }
            }
            if self.actions.apply(&event) {
                return Ok(());
            }
            if self.form.apply(&event) {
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
                if success {
                    if let Some(id) = &self.id {
                        context.navigate(self.routes.edit(&id.to_string()));
                    }
                }
                return Ok(());
            }
            match event.target.as_str() {
                ACTION_SAVE => self.save(context).await,
                ACTION_DELETE => self.delete(context).await,
                target => return Err(LiveError::not_found(format!("unknown event {target}"))),
            }
            Ok(())
        })
    }

    fn render(&self, context: RenderContext<'_>) -> Html {
        let body = match &self.error {
            Some(error) => {
                let back = back_link(R::plural_label(), self.routes.index());
                context.render(failure_view(error, Some(back), self.location.clone()))
            }
            None => {
                let cancel = self.routes.index();
                render_form(
                    &context,
                    R::form(),
                    Button::make(i18n::label(&context, &self.submit_label))
                        .action(ACTION_SAVE)
                        .color(Color::Primary),
                    Some(Link::make(
                        i18n::label(&context, &self.cancel_label),
                        cancel,
                    )),
                )
            }
        };
        self.chrome().render(&context, body)
    }

    fn schema_state(&self) -> Value {
        self.form.state()
    }

    fn styles(&self) -> Vec<Style> {
        ResourcePage::styles()
    }
}
