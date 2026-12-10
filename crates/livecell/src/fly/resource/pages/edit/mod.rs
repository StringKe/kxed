//! 编辑页：按 URL 里的 id 取回记录，填进表单，保存写回。记录在每次 mount 时重新取回，换进程重挂之后页面不依赖任何进程内状态。

mod load;
mod origin;
mod submit;
mod version;

pub(crate) use origin::{edit_from_view, view_return};

use super::form::{self, FormView};
use super::runner_of;
use crate::fly::i18n;
use crate::fly::resource::feedback::{back_link, failure_view, header_delete};
use crate::fly::resource::{
    access::authorize,
    actions::{ActionState, PageHeader},
    prepend_secret_reveal, OneTimeSecret, ResourceAccess, ResourceContract, ResourceError,
    ResourceOperation, ResourcePage, ResourceRoutes, ACTION_DELETE, ACTION_DISMISS_SECRET,
    ACTION_SAVE,
};
use crate::sdui::{Button, Color, FormState, Link, SchemaRender};
use crate::sdui::{
    ComponentEvent, ComponentOperation, EventCtx, Html, Language, LiveComponent, LiveError,
    LiveResult, MessageArg, MountCtx, PageLanguage, RenderCtx, Style, Text,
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
    access: ResourceAccess,
    actions: ActionState,
    error: Option<ResourceError>,
    form_error: Option<String>,
    refresh_pending: bool,
    /// `heading` 没有 ctx，页头按 mount 存下的语言取文案。
    language: Language,
    revealed_secret: Option<OneTimeSecret>,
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
            access: ResourceAccess::none(),
            actions: ActionState::new(R::actions()),
            error: None,
            form_error: None,
            refresh_pending: false,
            language: Language::default(),
            revealed_secret: None,
        }
    }

    fn edit_heading(&self, record: impl Into<MessageArg>) -> String {
        let args = [("record", record.into())];
        i18n::text(&self.language, "fly-edit-heading", &args)
    }

    /// 记录取回前的标题拼资源名，取回后拼记录名：两者在中文里的空格规则不同，各用一条文案。
    fn default_heading(page: &impl PageLanguage) -> String {
        let resource = R::localized_label(page).into();
        i18n::text(page, "fly-edit-title", &[("resource", resource)])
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

    /// 上一次保存或删除失败的服务错误，显示在提交区上方，下一次提交时清除。
    pub fn form_error(&self) -> Option<&str> {
        self.form_error.as_deref()
    }

    pub fn document_title(&self) -> Option<&str> {
        self.page.document_title()
    }

    fn chrome(&self) -> ResourcePage {
        let mut page = self.page.clone();
        // 没有记录时页头保留 mount 设好的「编辑 + 资源名」，状态标题只出现在结果页。
        let language = &self.language;
        if self.error.as_ref().is_some_and(ResourceError::is_not_found) {
            return page.heading(i18n::text(language, "fly-record-not-found", &[]));
        }
        if self.auto_heading && !self.record.is_null() {
            page = page.heading(self.edit_heading(R::record_label(&self.record, language)));
        }
        if self.error.is_some() {
            return page;
        }
        let mut header = PageHeader {
            primary_taken: true,
            ..PageHeader::default()
        };
        if self.deletable
            && self.resource.supports_delete()
            && self.id.is_some()
            && self.access.allows(ResourceOperation::Delete)
        {
            let recoverable = self.access.allows(ResourceOperation::Restore);
            header.delete = Some(header_delete(R::localized_label(language), recoverable));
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
        if self.error.as_ref().is_some_and(ResourceError::is_not_found) {
            return Some(i18n::text(&self.language, "fly-record-not-found", &[]));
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
        let authorized = match authorize(
            &self.resource,
            ctx.viewer(),
            self.id.as_ref(),
            ResourceOperation::Update,
        )
        .await
        {
            Ok(access) => self
                .actions
                .refresh(
                    &self.resource,
                    ctx.viewer(),
                    runner_of(ctx.procedures()),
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
                self.form_error = Some(error.localized_message(&ctx));
                return Ok(());
            }
            Err(error) => {
                self.access = ResourceAccess::none();
                self.record = Value::Null;
                self.form = FormState::new();
                self.actions.clear();
                self.revealed_secret = None;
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
                if let Some(id) = &self.id {
                    ctx.navigate(self.edit_url(&id.to_string()));
                }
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

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        if let Some(error) = &self.error {
            let back = back_link(R::localized_plural_label(&ctx), self.list.clone());
            let body = ctx.render(failure_view(error, Some(back), self.location.clone()));
            return self.chrome().render_outcome(body);
        }
        self.version.remember(&ctx, R::version_field());
        let submit = if self.refresh_pending {
            Button::make(i18n::text(&ctx, "fly-reload-record", &[]))
                .action(submit::ACTION_RELOAD)
                .color(Color::Primary)
        } else {
            Button::make(i18n::label(&ctx, &self.submit_label))
                .action(ACTION_SAVE)
                .color(Color::Primary)
        };
        let body = form::render(
            &ctx,
            FormView {
                schema: self.resource.edit_form(),
                key: Some(self.version.form_key()),
                submit,
                cancel: Link::make(i18n::label(&ctx, &self.cancel_label), self.cancel_url())
                    .skeleton(self.cancel_skeleton()),
                error: self.form_error.as_deref(),
                unsaved: !self.refresh_pending && (self.form.is_dirty() || self.version.restored()),
                submit_any_step: true,
            },
        );
        let body = prepend_secret_reveal(&ctx, self.revealed_secret.as_ref(), body);
        self.chrome().render(&ctx, body)
    }

    fn schema_state(&self) -> Value {
        self.form.state()
    }

    fn styles(&self) -> Vec<Style> {
        ResourcePage::styles()
    }
}
