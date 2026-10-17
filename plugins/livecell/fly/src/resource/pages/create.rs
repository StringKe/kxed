//! 新建页：一份空表单加保存。保存成功后按 `AfterCreate` 跳转，跳转走 URL，
//! 因此新建出来的记录在任何进程上都能被同一条地址打开。

use super::form::{self, FormView};
use crate::i18n;
use crate::resource::feedback::{back_link, failure_view, form_write_error, notify_error};
use crate::resource::{
    access::authorize,
    actions::{ActionState, PageHeader},
    ResourceContract, ResourceError, ResourceOperation, ResourcePage, ResourceRoutes, ACTION_SAVE,
};
use kxed_livecell_sdui::{Button, Color, FormState, Link, SchemaRender};
use kxed_livecell_sdui::{
    Catalog, ComponentEvent, ComponentOperation, EventCtx, Html, LiveComponent, LiveError,
    LiveResult, Locale, MountCtx, RenderCtx, Style, Text,
};
use serde_json::Value;
use std::sync::Arc;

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
    form_error: Option<String>,
    locale: Locale,
    catalog: Option<Arc<Catalog>>,
}

impl<R: ResourceContract> CreatePage<R> {
    pub fn make(resource: R) -> Self {
        Self::with_routes(resource, R::routes())
    }

    /// 关联页面保存与取消时都返回当前父记录的地址。
    pub fn with_routes(resource: R, routes: ResourceRoutes) -> Self {
        let locale = Locale::en();
        let heading = Self::default_heading(None, &locale);
        Self {
            resource,
            routes,
            form: FormState::new(),
            page: ResourcePage::make(heading.clone()).title(heading),
            auto_heading: true,
            submit_label: Text::msg("fly-create"),
            cancel_label: Text::msg("fly-cancel"),
            after_create: AfterCreate::Index,
            actions: ActionState::new(R::actions()),
            error: None,
            form_error: None,
            locale,
            catalog: None,
        }
    }

    fn default_heading(catalog: Option<&Catalog>, locale: &Locale) -> String {
        i18n::text(
            catalog,
            locale,
            "fly-create-heading",
            &[("resource", R::localized_label(locale).into())],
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

    /// 上一次提交失败的服务错误，显示在提交区上方，下一次提交时清除。
    pub fn form_error(&self) -> Option<&str> {
        self.form_error.as_deref()
    }

    pub fn document_title(&self) -> Option<&str> {
        self.page.document_title()
    }

    async fn save(&mut self, ctx: &mut EventCtx<'_>) {
        self.form_error = None;
        let validator = R::validator();
        let dehydrator = R::dehydrator();
        let submitted = self
            .form
            .submit_localized(&validator, &dehydrator, ctx, &self.locale);
        let Some(data) = submitted else {
            return;
        };
        let outcome = self.resource.create(ctx.viewer(), &data).await;
        match outcome {
            Ok(id) => {
                let created = i18n::text(
                    self.catalog.as_deref(),
                    &self.locale,
                    "fly-created",
                    &[("resource", R::localized_label(&self.locale).into())],
                );
                ctx.notify("success", created);
                let url = match self.after_create {
                    AfterCreate::Index => self.routes.index(),
                    AfterCreate::Edit => self.routes.edit(&id.to_string()),
                };
                ctx.navigate(url);
            }
            // 记录可能已经落库，留在表单上再点保存会多建一条。
            Err(error) if error.is_unconfirmed() => {
                notify_error(ctx, self.catalog.as_deref(), &self.locale, &error);
                ctx.navigate(self.routes.index());
            }
            Err(error) => {
                let catalog = self.catalog.as_deref();
                self.form_error = form_write_error(ctx, catalog, &self.locale, &error);
            }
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
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        let reason = ctx.reason();
        self.locale = ctx.locale().clone();
        self.catalog = ctx.catalog().cloned();
        self.actions.localize(ctx);
        if self.auto_heading {
            let heading = Self::default_heading(self.catalog.as_deref(), &self.locale);
            self.page = self.page.clone().heading(heading.clone()).title(heading);
        }
        if let Err(error) = authorize(
            &self.resource,
            ctx.viewer(),
            None,
            ResourceOperation::Create,
        )
        .await
        {
            self.error = Some(error);
            return super::mount_outcome(ctx, self.error.as_ref());
        }
        let blank = self.resource.blank_form();
        let prepared = self.resource.mount_form(ctx.viewer(), reason, blank).await;
        match prepared {
            Ok(form) => self.form.fill(form),
            Err(error) => self.error = Some(error),
        }
        if self.error.is_none() {
            if let Err(error) = self
                .actions
                .refresh(&self.resource, ctx.viewer(), [], false)
                .await
            {
                self.form = FormState::new();
                self.actions.clear();
                self.error = Some(error);
            }
        }
        super::mount_outcome(ctx, self.error.as_ref())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if self.error.is_some() {
            return Ok(());
        }
        let authorized = match authorize(
            &self.resource,
            ctx.viewer(),
            None,
            ResourceOperation::Create,
        )
        .await
        {
            Ok(_) => {
                self.actions
                    .refresh(&self.resource, ctx.viewer(), [], false)
                    .await
            }
            Err(error) => Err(error),
        };
        match authorized {
            Ok(()) => {}
            // 权限查询暂时失败只拒绝本次事件，表单保留，下一个事件重新授权。
            Err(error) if error.is_retryable() => {
                let message = error.localized_message(self.catalog.as_deref(), &self.locale);
                self.form_error = Some(message);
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
            .dispatch(&self.resource, &event, ctx, None)
            .await
        {
            if success {
                ctx.navigate(self.routes.create());
            }
            return Ok(());
        }
        if event.target != ACTION_SAVE {
            return Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            )));
        }
        self.save(ctx).await;
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        let body = match &self.error {
            Some(error) => {
                let back = back_link(R::localized_plural_label(&self.locale), self.routes.index());
                ctx.render(failure_view(error, Some(back), self.routes.create()))
            }
            None => form::render(
                &ctx,
                FormView {
                    schema: R::form(),
                    submit: Button::make(i18n::label(&ctx, &self.submit_label))
                        .action(ACTION_SAVE)
                        .color(Color::Primary),
                    cancel: Link::make(i18n::label(&ctx, &self.cancel_label), self.routes.index()),
                    error: self.form_error.as_deref(),
                    unsaved: self.form.is_dirty(),
                },
            ),
        };
        let page = if self.error.is_none() {
            self.actions
                .page(self.page.clone(), None, PageHeader::default())
        } else {
            self.page.clone()
        };
        page.render(&ctx, body)
    }

    fn schema_state(&self) -> Value {
        self.form.state()
    }

    fn styles(&self) -> Vec<Style> {
        ResourcePage::styles()
    }
}
