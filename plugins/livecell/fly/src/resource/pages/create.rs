//! 新建页：一份空表单加保存。保存成功后按 `AfterCreate` 跳转，跳转走 URL，
//! 因此新建出来的记录在任何进程上都能被同一条地址打开。

use crate::i18n;
use crate::resource::feedback::{back_link, failure_view, notify_error, report_write_error};
use crate::resource::{
    access::authorize,
    actions::{ActionState, PageHeader},
    ResourceContract, ResourceError, ResourceOperation, ResourcePage, ResourceRoutes, ACTION_SAVE,
};
use kxed_livecell_sdui::{render_form, Button, Color, FormState, Link, SchemaRender};
use kxed_livecell_sdui::{
    ComponentEvent, ComponentFuture, ComponentOperation, EventContext, Html, LiveComponent,
    LiveError, Locale, MountContext, RenderContext, Style, Text,
};
use serde_json::Value;

/// 保存成功后去哪一页。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AfterCreate {
    /// 回列表页。
    Index,
    /// 进新建记录的编辑页。
    Edit,
}

pub struct CreatePage<R: ResourceContract> {
    resource: R,
    routes: ResourceRoutes,
    form: FormState,
    page: ResourcePage,
    auto_heading: bool,
    submit_label: Text,
    cancel_label: Text,
    after_create: AfterCreate,
    actions: ActionState,
    error: Option<ResourceError>,
    locale: Locale,
}

impl<R: ResourceContract> CreatePage<R> {
    pub fn new(resource: R) -> Self {
        Self::with_routes(resource, R::routes())
    }

    /// 关联页面保存与取消时都返回当前父记录的地址。
    pub fn with_routes(resource: R, routes: ResourceRoutes) -> Self {
        let locale = Locale::en();
        let heading = Self::default_heading(&locale);
        Self {
            resource,
            routes,
            form: FormState::new(),
            page: ResourcePage::new(heading.clone()).title(heading),
            auto_heading: true,
            submit_label: Text::msg("fly-create"),
            cancel_label: Text::msg("fly-cancel"),
            after_create: AfterCreate::Index,
            actions: ActionState::new(R::actions()),
            error: None,
            locale,
        }
    }

    fn default_heading(locale: &Locale) -> String {
        i18n::text(
            locale,
            "fly-create-heading",
            &[("resource", R::label().into())],
        )
    }

    pub fn page(mut self, page: ResourcePage) -> Self {
        self.page = page;
        self.auto_heading = false;
        self
    }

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

    pub fn after_create(mut self, after: AfterCreate) -> Self {
        self.after_create = after;
        self
    }

    pub fn resource(&self) -> &R {
        &self.resource
    }

    pub fn form_state(&self) -> &FormState {
        &self.form
    }

    pub fn document_title(&self) -> Option<&str> {
        self.page.document_title()
    }

    async fn save(&mut self, context: &mut EventContext<'_>) {
        let validator = R::validator();
        let dehydrator = R::dehydrator();
        let submitted = self
            .form
            .submit_localized(&validator, &dehydrator, context, &self.locale);
        let Some(data) = submitted else {
            return;
        };
        let outcome = self.resource.create(context.viewer(), &data).await;
        match outcome {
            Ok(id) => {
                let created = i18n::text(
                    &self.locale,
                    "fly-created",
                    &[("resource", R::label().into())],
                );
                context.notify("success", created);
                let url = match self.after_create {
                    AfterCreate::Index => self.routes.index(),
                    AfterCreate::Edit => self.routes.edit(&id.to_string()),
                };
                context.navigate(url);
            }
            // 记录可能已经落库，留在表单上再点保存会多建一条。
            Err(error) if error.is_unconfirmed() => {
                notify_error(context, &self.locale, &error);
                context.navigate(self.routes.index());
            }
            Err(error) => report_write_error(context, &self.locale, &error, str::to_string),
        }
    }
}

impl<R: ResourceContract> LiveComponent for CreatePage<R> {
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

    /// 初始值经 `mount_form` 过一手，一次性副作用由实现方按 `MountReason` 自行抑制。
    fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        let reason = context.reason();
        self.locale = context.locale().clone();
        self.actions.localize(&self.locale);
        if self.auto_heading {
            let heading = Self::default_heading(&self.locale);
            self.page = self.page.clone().heading(heading.clone()).title(heading);
        }
        Box::pin(async move {
            if let Err(error) = authorize(
                &self.resource,
                context.viewer(),
                None,
                ResourceOperation::Create,
            )
            .await
            {
                self.error = Some(error);
                return super::mount_outcome(context, self.error.as_ref());
            }
            let blank = self.resource.blank_form();
            let prepared = self
                .resource
                .mount_form(context.viewer(), reason, blank)
                .await;
            match prepared {
                Ok(form) => self.form.fill(form),
                Err(error) => self.error = Some(error),
            }
            if self.error.is_none() {
                if let Err(error) = self
                    .actions
                    .refresh(&self.resource, context.viewer(), [], false)
                    .await
                {
                    self.form = FormState::new();
                    self.actions.clear();
                    self.error = Some(error);
                }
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
                None,
                ResourceOperation::Create,
            )
            .await
            {
                Ok(_) => {
                    self.actions
                        .refresh(&self.resource, context.viewer(), [], false)
                        .await
                }
                Err(error) => Err(error),
            };
            match authorized {
                Ok(()) => {}
                // 权限查询暂时失败只拒绝本次事件，表单保留，下一个事件重新授权。
                Err(error) if error.is_retryable() => {
                    notify_error(context, &self.locale, &error);
                    return Ok(());
                }
                Err(error) => {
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
                    context.navigate(self.routes.create());
                }
                return Ok(());
            }
            if event.target != ACTION_SAVE {
                return Err(LiveError::not_found(format!(
                    "unknown event {}",
                    event.target
                )));
            }
            self.save(context).await;
            Ok(())
        })
    }

    fn render(&self, context: RenderContext<'_>) -> Html {
        let body = match &self.error {
            Some(error) => {
                let back = back_link(R::plural_label(), self.routes.index());
                context.render(failure_view(error, Some(back), self.routes.create()))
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
        let page = if self.error.is_none() {
            self.actions
                .page(self.page.clone(), None, PageHeader::default())
        } else {
            self.page.clone()
        };
        page.render(&context, body)
    }

    fn schema_state(&self) -> Value {
        self.form.state()
    }

    fn styles(&self) -> Vec<Style> {
        ResourcePage::styles()
    }
}
