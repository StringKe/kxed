//! 新建页：一份空表单加保存。保存成功后按 `AfterCreate` 跳转，跳转走 URL，因此新建出来的记录在任何进程上都能被同一条地址打开。

mod save;

use super::form::{self, FormView};
use super::{AfterCreate, runner_of};
use crate::Viewer;
use crate::fly::i18n;
use crate::fly::parts::form::{
    ACTION_SAVE_CANCEL_CONFIRM, ACTION_SAVE_CONFIRM, PendingSaveConfirm,
};
use crate::fly::resource::{
    ACTION_DISMISS_FEEDBACK, ACTION_DISMISS_SECRET, ACTION_SAVE, FormScope, OneTimeSecret,
    PageFeedback, ResourceContract, ResourceError, ResourceOperation, ResourcePage, ResourceRoutes,
    access::authorize,
    actions::{ActionState, PageHeader, collect_schema_actions},
    hook_bridge, render_secret_reveal,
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
    /// 不设时跟随 `PanelDefaults`。
    after_create: Option<AfterCreate>,
    actions: ActionState,
    error: Option<ResourceError>,
    form_error: Option<String>,
    pending_confirm: Option<PendingSaveConfirm>,
    revealed_secret: Option<OneTimeSecret>,
    feedback: PageFeedback,
    /// 面包屑末段只写「新建」：上一段已是资源列表名，再写「新建订单」就重复了。
    crumb: String,
}

impl<R: ResourceContract> CreatePage<R> {
    pub fn make(resource: R) -> Self {
        Self::with_routes(resource, R::routes())
    }

    /// 关联页面保存与取消时都返回当前父记录的地址。
    pub fn with_routes(resource: R, routes: ResourceRoutes) -> Self {
        let heading = Self::default_heading(&Language::default());
        let extra = collect_schema_actions(&resource.form_for(FormScope::Create));
        let actions = ActionState::with_extra(resource.actions(), extra);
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
            after_create: None,
            actions,
            error: None,
            form_error: None,
            pending_confirm: None,
            revealed_secret: None,
            feedback: PageFeedback::default(),
            crumb: i18n::text(&Language::default(), "fly-create-breadcrumb", &[]),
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

    value_builders! {
        submit_label(label: impl Into<Text>) => submit_label = label.into();
        cancel_label(label: impl Into<Text>) => cancel_label = label.into();
        after_create(after: AfterCreate) => after_create = Some(after);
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

    fn fail_page(&mut self, error: ResourceError) {
        self.form = FormState::new();
        self.pending_confirm = None;
        self.actions.clear();
        self.revealed_secret = None;
        self.feedback.clear();
        self.error = Some(error);
    }

    async fn authorize_create(&self, viewer: &Viewer) -> Result<(), ResourceError> {
        authorize(&self.resource, viewer, None, ResourceOperation::Create)
            .await
            .map(|_| ())
            .map_err(ResourceError::for_create)
    }

    fn handle_auth_error(&mut self, error: ResourceError, ctx: &EventCtx<'_>) {
        if error.is_retryable() {
            self.form_error = Some(error.localized_message(ctx));
        } else {
            self.fail_page(error);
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

    fn breadcrumb_label(&self) -> Option<String> {
        Some(self.crumb.clone())
    }

    fn subheading(&self) -> Option<String> {
        self.page.current_subheading().map(str::to_string)
    }

    /// 初始值经 `mount_form` 过一手，一次性副作用由实现方按 `MountReason` 自行抑制。
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        let reason = ctx.reason();
        self.list = self.routes.return_to(ctx.query());
        self.crumb = i18n::text(&ctx, "fly-create-breadcrumb", &[]);
        if self.auto_heading {
            let heading = Self::default_heading(&ctx);
            self.page = self.page.clone().heading(heading.clone()).title(heading);
        }
        self.page = self.copy.apply(self.page.clone(), &ctx);
        if let Err(error) = self.authorize_create(ctx.viewer()).await {
            self.error = Some(error);
            return super::mount_outcome(ctx, self.error.as_ref());
        }
        let lang = ctx.language();
        let form_viewer = ctx.viewer().with_fresh_result();
        let (form_res, actions_res) = tokio::join!(
            form::mount_create_form(&self.resource, &form_viewer, reason, &lang, &mut self.form),
            self.actions.refresh(
                &self.resource,
                ctx.viewer(),
                runner_of(ctx.procedures()),
                [],
                false,
            ),
        );
        if let Err(error) = form_res.and(actions_res) {
            if let Some(store) = self.resource.feedback() {
                store.clear(&form_viewer);
                store.clear(ctx.viewer());
            }
            self.fail_page(error);
        } else {
            if let Some(secret) = self
                .resource
                .secret_reveal()
                .and_then(|store| store.take(ctx.viewer()))
            {
                self.revealed_secret = Some(secret);
            }
            let store = self.resource.feedback();
            self.feedback
                .replace_taken(store, ctx.viewer(), ACTION_DISMISS_FEEDBACK);
            self.feedback
                .push_taken(store, &form_viewer, ACTION_DISMISS_FEEDBACK);
        }
        super::mount_outcome(ctx, self.error.as_ref())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if self.error.is_some() {
            return Ok(());
        }
        if let Err(error) = self.authorize_create(ctx.viewer()).await {
            self.actions.keep_modal(&event, &error, ctx);
            self.handle_auth_error(error, ctx);
            return Ok(());
        }
        if self.actions.apply(&event, ctx) {
            return Ok(());
        }
        if form::apply_change(
            &self.resource,
            FormScope::Create,
            &mut self.form,
            &event,
            ctx,
        )
        .await?
        {
            self.pending_confirm = None;
            self.feedback.replace_if_taken(
                self.resource.feedback(),
                ctx.viewer(),
                ACTION_DISMISS_FEEDBACK,
            );
            return Ok(());
        }
        let ComponentOperation::Call { params, .. } = &event.operation else {
            return Ok(());
        };
        if event.target == ACTION_DISMISS_FEEDBACK {
            self.feedback.dismiss(params);
            return Ok(());
        }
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
            self.actions.keep_modal(&event, &error, ctx);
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
            } else if let Some(store) = self.resource.feedback() {
                store.clear(ctx.viewer());
            }
            return Ok(());
        }
        match event.target.as_str() {
            ACTION_SAVE => self.save(ctx).await,
            ACTION_SAVE_CONFIRM => self.confirm_save(ctx).await,
            ACTION_SAVE_CANCEL_CONFIRM => self.pending_confirm = None,
            ACTION_DISMISS_SECRET => self.revealed_secret = None,
            target => return Err(LiveError::not_found(format!("unknown event {target}"))),
        }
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
                            .skeleton(self.routes.skeletons().list.clone());
                    form::render(
                        ctx,
                        FormView {
                            schema: self.resource.form_for(FormScope::Create),
                            key: None,
                            submit,
                            cancel,
                            error: self.form_error.as_deref(),
                            pending_confirm: self
                                .pending_confirm
                                .as_ref()
                                .map(PendingSaveConfirm::confirm),
                            unsaved: self.form.is_dirty(),
                            local_choices: !self.form.has_wildcard_watcher(),
                            submit_any_step: false,
                        },
                    )
                };
                let body = Lazy::new(|s| {
                    crate::store::rendered::upload_page(Some(self.routes.key().to_owned()), None);
                    render_secret_reveal(&ctx, self.revealed_secret.as_ref(), s);
                    self.feedback.render(&ctx, s);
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
