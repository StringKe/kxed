//! 编辑页：按 URL 里的 id 取回记录，填进表单，保存写回。记录在每次 mount 时重新取回，换进程重挂之后页面不依赖任何进程内状态。

mod chrome;
mod load;
mod origin;
mod submit;
mod version;

pub(crate) use origin::{edit_from_view, view_return};

use super::form::{self, FormView};
use super::{runner_of, AfterUpdate};
use crate::fly::i18n;
use crate::fly::resource::hook_bridge;
use crate::fly::resource::{
    access::authorize, actions::ActionState, render_secret_reveal, OneTimeSecret, PageFeedback,
    ResourceAccess, ResourceContract, ResourceError, ResourceOperation, ResourcePage,
    ResourceRoutes, ACTION_DELETE, ACTION_DISMISS_FEEDBACK, ACTION_DISMISS_SECRET, ACTION_SAVE,
};
use crate::hooks::HookResourcePageKind;
use crate::sdui::{Button, Color, FormState, Link};
use crate::sdui::{
    ComponentEvent, ComponentOperation, EventCtx, Language, Lazy, LiveComponent, LiveError,
    LiveResult, MountCtx, RenderCtx, RenderSsr, Style, Text,
};
use serde_json::Value;

pub struct EditPage<R: ResourceContract> {
    resource: R,
    routes: ResourceRoutes,
    location: String,
    /// 回列表的地址，带着进入本页前列表的筛选、排序与分页。
    list: String,
    /// 从详情进入时的详情地址，取消回到这里。
    view: Option<String>,
    id: Option<R::Id>,
    record: Value,
    version: version::DraftVersion,
    form: FormState,
    page: ResourcePage,
    submit_label: Text,
    cancel_label: Text,
    auto_heading: bool,
    copy: super::PageCopy,
    deletable: bool,
    /// 不设时跟随 `PanelDefaults`。
    after_update: Option<AfterUpdate>,
    access: ResourceAccess,
    actions: ActionState,
    error: Option<ResourceError>,
    form_error: Option<String>,
    refresh_pending: bool,
    /// `heading` 没有 ctx，页头按 mount 存下的语言取文案。
    language: Language,
    revealed_secret: Option<OneTimeSecret>,
    feedback: PageFeedback,
}

impl<R: ResourceContract> EditPage<R> {
    pub fn make(resource: R) -> Self {
        Self::with_routes(resource, R::routes())
    }

    /// 关联页面的记录参数与返回地址取自绑定后的路由。
    pub fn with_routes(resource: R, routes: ResourceRoutes) -> Self {
        let heading = Self::default_heading(&Language::default());
        Self {
            location: routes.index(),
            list: routes.index(),
            view: None,
            resource,
            routes,
            id: None,
            record: Value::Null,
            version: Default::default(),
            form: FormState::new(),
            page: ResourcePage::make(heading.clone()).title(heading),
            submit_label: Text::msg("fly-save"),
            cancel_label: Text::msg("fly-cancel"),
            auto_heading: true,
            copy: Default::default(),
            deletable: true,
            after_update: None,
            access: ResourceAccess::none(),
            actions: ActionState::new(R::actions()),
            error: None,
            form_error: None,
            refresh_pending: false,
            language: Language::default(),
            revealed_secret: None,
            feedback: PageFeedback::default(),
        }
    }

    pub fn page(mut self, page: ResourcePage) -> Self {
        self.page = page;
        self.auto_heading = false;
        self
    }

    /// 固定标题。不设时标题按记录算：`Edit` 加 `ResourceContract::record_label`。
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
        /// 去掉页头的删除动作。
        without_delete() => deletable = false;
        after_update(after: AfterUpdate) => after_update = Some(after);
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

    /// 上一次保存或删除失败的服务错误，显示在提交区上方，下一次提交时清除。
    pub fn form_error(&self) -> Option<&str> {
        self.form_error.as_deref()
    }

    pub fn document_title(&self) -> Option<&str> {
        self.page.document_title()
    }
}

impl<R: ResourceContract> LiveComponent for EditPage<R> {
    /// 文档标题固定在页面类型上，页头在取回记录后换成记录名，两者读同一条渲染路径。
    fn title(&self) -> Option<String> {
        if let Some(error) = &self.error {
            return Some(i18n::text(&self.language, error.status_heading(), &[]));
        }
        self.page.document_title().map(str::to_string)
    }

    /// 记录不存在时首屏状态是真实的 404，同时让多标签页栏不收录这一页。
    fn status(&self) -> Option<u16> {
        self.error.as_ref().and_then(ResourceError::page_status)
    }

    fn heading(&self) -> Option<String> {
        Some(self.chrome().current_heading().to_string())
    }

    fn subheading(&self) -> Option<String> {
        self.page.current_subheading().map(str::to_string)
    }

    /// 详情页的页头就是记录名，面包屑的详情一段与它同名；取不回记录时不给，外壳退回通用名。
    fn parent_label(&self) -> Option<String> {
        (self.error.is_none() && !self.record.is_null())
            .then(|| R::record_label(&self.record, &self.language))
    }

    /// 每次 mount 都重新取回记录：Initial、Navigate 与 Remount 都不依赖上一个进程的内存。
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        let reason = ctx.reason();
        let raw = self.routes.id_of(ctx).map(str::to_string);
        self.location = super::location(ctx);
        self.list = self.routes.return_to(ctx.query());
        self.view = raw
            .as_deref()
            .and_then(|raw| view_return(&self.routes, raw, ctx.query()));
        self.language = ctx.language();
        if self.auto_heading {
            let heading = Self::default_heading(&ctx);
            self.page = self.page.clone().heading(heading.clone()).title(heading);
        }
        self.page = self.copy.apply(self.page.clone(), &self.language);
        match raw.and_then(|raw| raw.parse::<R::Id>().ok()) {
            Some(id) => {
                self.load(ctx.viewer(), runner_of(ctx.procedures()), id, reason)
                    .await
            }
            None => self.error = Some(super::missing_id()),
        }
        let attempt = super::denied_mount(ctx, &self.routes);
        super::report_denied_mount::<R>(attempt, self.error.as_ref(), "edit").await;
        self.version.bind::<R>(ctx, &self.record);
        if self.version.requires_reload() {
            self.form_error = Some(ResourceError::version_conflict().localized_message(&*ctx));
        }
        super::mount_outcome(ctx, self.error.as_ref())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if self.error.is_some() {
            return Ok(());
        }
        match authorize(
            &self.resource,
            ctx.viewer(),
            self.id.as_ref(),
            ResourceOperation::Update,
        )
        .await
        {
            Ok(access) => self.access = access,
            // 权限查询暂时失败只拒绝本次事件，表单保留，下一个事件重新授权。
            Err(error) if error.is_retryable() => {
                self.actions.keep_modal(&event, &error, ctx);
                self.form_error = Some(error.localized_message(&ctx));
                return Ok(());
            }
            Err(error) => {
                self.fail_auth(error);
                return Ok(());
            }
        }
        if self.actions.apply(&event, ctx.fields()) {
            return Ok(());
        }
        if form::apply_change(&self.resource, &mut self.form, &event, ctx).await {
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
                self.id.iter().map(ToString::to_string),
                false,
            )
            .await
        {
            if error.is_retryable() {
                self.actions.keep_modal(&event, &error, ctx);
                self.form_error = Some(error.localized_message(&ctx));
            } else {
                self.fail_auth(error);
            }
            return Ok(());
        }
        if let Some(success) = self
            .actions
            .dispatch(&self.resource, &event, ctx, None)
            .await
        {
            if success {
                if let Some(id) = &self.id {
                    ctx.navigate(self.edit_url(&id.to_string()));
                }
            } else if let Some(store) = self.resource.feedback() {
                store.clear(ctx.viewer());
            }
            return Ok(());
        }
        match event.target.as_str() {
            ACTION_SAVE => self.save(ctx).await,
            ACTION_DISMISS_SECRET => self.revealed_secret = None,
            submit::ACTION_RELOAD => self.reload_record(ctx).await,
            ACTION_DELETE => self.delete(ctx).await,
            target => return Err(LiveError::not_found(format!("unknown event {target}"))),
        }
        Ok(())
    }

    fn render<'a>(&'a self, ctx: RenderCtx<'a>) -> impl RenderSsr + 'a {
        hook_bridge::page::<R>(
            ctx,
            HookResourcePageKind::Edit,
            self.error.as_ref(),
            || (self.chrome(), self.list.clone(), self.location.clone()),
            |ctx, sink| {
                self.version.remember(&ctx, R::version_field());
                let form = || {
                    let submit = if self.refresh_pending {
                        Button::make(i18n::text(&ctx, "fly-reload-record", &[]))
                            .action(submit::ACTION_RELOAD)
                            .color(Color::Primary)
                    } else {
                        Button::make(i18n::label(&ctx, &self.submit_label))
                            .action(ACTION_SAVE)
                            .color(Color::Primary)
                    };
                    form::render_with_validation(
                        ctx,
                        FormView {
                            schema: self.resource.edit_form(),
                            key: Some(self.version.form_key()),
                            submit,
                            cancel: Link::make(
                                i18n::label(&ctx, &self.cancel_label),
                                self.cancel_url(),
                            )
                            .skeleton(self.cancel_skeleton()),
                            error: self.form_error.as_deref(),
                            unsaved: !self.refresh_pending
                                && (self.form.is_dirty() || self.version.restored()),
                            submit_any_step: true,
                        },
                        !self.refresh_pending,
                    )
                };
                let body = Lazy::new(|s| {
                    crate::store::rendered::upload_page(
                        Some(self.routes.key().to_owned()),
                        self.id.as_ref().map(ToString::to_string),
                    );
                    render_secret_reveal(&ctx, self.revealed_secret.as_ref(), s);
                    self.feedback.render(&ctx, s);
                    hook_bridge::wrap_edit_body(&self.resource, &ctx, &self.record, form, s);
                });
                sink.render(self.chrome().render(ctx, body));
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
