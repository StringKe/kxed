//! 新建页：一份空表单加保存。保存成功后按 `AfterCreate` 跳转，跳转走 URL，因此新建出来的记录在任何进程上都能被同一条地址打开。

use super::form::{self, FormView};
use super::{runner_of, AfterCreate};
use crate::fly::i18n;
use crate::fly::panel::PanelDefaults;
use crate::fly::resource::feedback::{form_write_error, notify_error};
use crate::fly::resource::hook_bridge;
use crate::fly::resource::{
    access::authorize,
    actions::{ActionState, PageHeader},
    render_secret_reveal, OneTimeSecret, ResourceContract, ResourceError, ResourceOperation,
    ResourcePage, ResourceRoutes, ACTION_DISMISS_SECRET, ACTION_SAVE,
};
use crate::hooks::HookResourcePageKind;
use crate::sdui::{
    Button, Color, ComponentEvent, ComponentOperation, EventCtx, FormState, Language, Lazy, Link,
    LiveComponent, LiveError, LiveResult, MountCtx, PageLanguage, RenderCtx, RenderSsr, Style,
    Text,
};
use serde_json::Value;

pub struct CreatePage<R: ResourceContract> {
    resource: R,
    routes: ResourceRoutes,
    /// 回列表的地址，带着进入本页前列表的筛选、排序与分页。
    list: String,
    form: FormState,
    page: ResourcePage,
    auto_heading: bool,
    copy: super::PageCopy,
    submit_label: Text,
    cancel_label: Text,
    after_create: AfterCreate,
    actions: ActionState,
    error: Option<ResourceError>,
    form_error: Option<String>,
    revealed_secret: Option<OneTimeSecret>,
}

impl<R: ResourceContract> CreatePage<R> {
    pub fn make(resource: R) -> Self {
        Self::with_routes(resource, R::routes())
    }

    /// 关联页面保存与取消时都返回当前父记录的地址。
    pub fn with_routes(resource: R, routes: ResourceRoutes) -> Self {
        let heading = Self::default_heading(&Language::default());
        Self {
            list: routes.index(),
            resource,
            routes,
            form: FormState::new(),
            page: ResourcePage::make(heading.clone()).title(heading),
            auto_heading: true,
            copy: Default::default(),
            submit_label: Text::msg("fly-create"),
            cancel_label: Text::msg("fly-cancel"),
            after_create: AfterCreate::Index,
            actions: ActionState::new(R::actions()),
            error: None,
            form_error: None,
            revealed_secret: None,
        }
    }

    fn default_heading(page: &impl PageLanguage) -> String {
        let resource = R::localized_label(page).into();
        i18n::text(page, "fly-create-heading", &[("resource", resource)])
    }

    pub fn page(mut self, page: ResourcePage) -> Self {
        self.page = page;
        self.auto_heading = false;
        self
    }

    pub fn heading(mut self, heading: impl Into<Text>) -> Self {
        self.copy.heading = Some(heading.into());
        self.auto_heading = false;
        self
    }

    pub fn subheading(mut self, subheading: impl Into<Text>) -> Self {
        self.copy.subheading = Some(subheading.into());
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

    /// 本页地址：重试与动作成功后重新进入新建页时仍记着列表地址。
    fn location(&self) -> String {
        self.routes
            .append_return_to(self.routes.create(), &self.list)
    }

    fn handle_auth_error(&mut self, error: ResourceError, ctx: &EventCtx<'_>) {
        if error.is_retryable() {
            self.form_error = Some(error.localized_message(ctx));
        } else {
            self.form = FormState::new();
            self.actions.clear();
            self.revealed_secret = None;
            self.error = Some(error);
        }
    }

    async fn save(&mut self, ctx: &mut EventCtx<'_>) {
        self.form_error = None;
        let validator = self.resource.create_validator();
        let dehydrator = self.resource.create_dehydrator();
        let Some(mut data) = self.form.submit(&validator, &dehydrator, ctx) else {
            crate::fly::resource::denied::rejected_on(
                &self.resource,
                ctx.viewer(),
                "create",
                crate::SubmitRejectionKind::Validation,
                [],
                ctx.error_fields(),
            )
            .await;
            return;
        };
        PanelDefaults::current().normalize_json_text(&mut data);
        let outcome = self.resource.create(ctx.viewer(), &data).await;
        match outcome {
            Ok(id) => {
                let resource = R::localized_label(&ctx).into();
                let created = i18n::text(&ctx, "fly-created", &[("resource", resource)]);
                ctx.notify("success", created);
                let url = match self.after_create {
                    AfterCreate::Index => self.list.clone(),
                    AfterCreate::Edit => self
                        .routes
                        .append_return_to(self.routes.edit(&id.to_string()), &self.list),
                };
                ctx.navigate(url);
            }
            // 记录可能已经落库，留在表单上再点保存会多建一条。
            Err(error) if error.is_unconfirmed() => {
                notify_error(ctx, &error);
                ctx.navigate(self.list.clone());
            }
            Err(error) => {
                self.form_error = form_write_error(ctx, &error);
                crate::fly::resource::denied::report_on(
                    &self.resource,
                    ctx.viewer(),
                    &error,
                    "create",
                    [],
                )
                .await;
            }
        }
    }
}

impl<R: ResourceContract> LiveComponent for CreatePage<R> {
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

    /// 初始值经 `mount_form` 过一手，一次性副作用由实现方按 `MountReason` 自行抑制。
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        let reason = ctx.reason();
        self.list = self.routes.return_to(ctx.query());
        if self.auto_heading {
            let heading = Self::default_heading(&ctx);
            self.page = self.page.clone().heading(heading.clone()).title(heading);
        }
        self.page = self.copy.apply(self.page.clone(), &ctx);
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
        let lang = ctx.language();
        let (form_res, actions_res) = tokio::join!(
            form::mount_create_form(&self.resource, ctx.viewer(), reason, &lang, &mut self.form),
            self.actions.refresh(
                &self.resource,
                ctx.viewer(),
                runner_of(ctx.procedures()),
                [],
                false,
            ),
        );
        if let Err(error) = form_res.and(actions_res) {
            self.form = FormState::new();
            self.actions.clear();
            self.revealed_secret = None;
            self.error = Some(error);
        } else if let Some(secret) = self
            .resource
            .secret_reveal()
            .and_then(|store| store.take(ctx.viewer()))
        {
            self.revealed_secret = Some(secret);
        }
        super::mount_outcome(ctx, self.error.as_ref())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if self.error.is_some() {
            return Ok(());
        }
        if let Err(error) = authorize(
            &self.resource,
            ctx.viewer(),
            None,
            ResourceOperation::Create,
        )
        .await
        {
            self.handle_auth_error(error, ctx);
            return Ok(());
        }
        if self.actions.apply(&event) || self.form.apply(&event) {
            return Ok(());
        }
        let ComponentOperation::Call { .. } = &event.operation else {
            return Ok(());
        };
        if let Err(error) = self
            .actions
            .refresh(
                &self.resource,
                ctx.viewer(),
                runner_of(ctx.procedures()),
                [],
                false,
            )
            .await
        {
            self.handle_auth_error(error, ctx);
            return Ok(());
        }
        if let Some(success) = self
            .actions
            .dispatch(&self.resource, &event, ctx, None)
            .await
        {
            if success {
                ctx.navigate(self.location());
            }
            return Ok(());
        }
        if event.target == ACTION_DISMISS_SECRET {
            self.revealed_secret = None;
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

    fn render<'a>(&'a self, ctx: RenderCtx<'a>) -> impl RenderSsr + 'a {
        hook_bridge::page::<R>(
            ctx,
            HookResourcePageKind::Create,
            self.error.as_ref(),
            || (self.page.clone(), self.list.clone(), self.location()),
            |ctx, sink| {
                let page = self
                    .actions
                    .page(self.page.clone(), None, PageHeader::default());
                let form = || {
                    let submit = Button::make(i18n::label(&ctx, &self.submit_label))
                        .action(ACTION_SAVE)
                        .color(Color::Primary);
                    let cancel =
                        Link::make(i18n::label(&ctx, &self.cancel_label), self.list.clone())
                            .skeleton(crate::sdui::RouteSkeleton::List);
                    form::render(
                        ctx,
                        FormView {
                            schema: self.resource.create_form(),
                            key: None,
                            submit,
                            cancel,
                            error: self.form_error.as_deref(),
                            unsaved: self.form.is_dirty(),
                            submit_any_step: false,
                        },
                    )
                };
                let body = Lazy::new(|s| {
                    crate::store::rendered::upload_page(Some(self.routes.key().to_owned()), None);
                    render_secret_reveal(&ctx, self.revealed_secret.as_ref(), s);
                    hook_bridge::wrap_create_body(&self.resource, &ctx, form, s);
                });
                sink.render(page.render(ctx, body));
            },
        )
    }

    fn schema_state(&self) -> Value {
        self.form.state()
    }

    fn styles(&self) -> Vec<Style> {
        ResourcePage::styles()
    }
}
