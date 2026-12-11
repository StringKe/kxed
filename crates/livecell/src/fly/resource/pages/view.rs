//! 详情页：按 URL 里的 id 取回记录，渲染成只读 Infolist。这一页不写状态，记录每次 mount 重新取回。

use super::runner_of;
use super::view_extras::{combine_detail_and_relations, merge_styles, CopyableHeading};
use crate::fly::i18n;
use crate::fly::resource::embedded_relations::EmbeddedRelationsState;
use crate::fly::resource::feedback::{back_link, failure_view, header_delete, notify_error};
use crate::fly::resource::{
    access::authorize,
    actions::{ActionState, PageHeader},
    prepend_secret_reveal, OneTimeSecret, ResourceAccess, ResourceContract, ResourceError,
    ResourceOperation, ResourcePage, ResourceRoutes, ACTION_DELETE, ACTION_DISMISS_SECRET,
};
use crate::sdui::actions::Link;
use crate::sdui::ProcedureRunner;
use crate::sdui::{
    Color, ComponentEvent, ComponentOperation, EventCtx, Html, Language, LiveComponent, LiveError,
    LiveResult, MountCtx, RenderCtx, RouteSkeleton, SchemaRender, Style, Text, Viewer,
};
use serde_json::Value;

pub struct ViewPage<R: ResourceContract> {
    pub(super) resource: R,
    routes: ResourceRoutes,
    location: String,
    /// 回列表的地址，带着进入本页前列表的筛选、排序与分页。
    list: String,
    id: Option<R::Id>,
    pub(super) record: Value,
    pub(super) page: ResourcePage,
    pub(super) edit_label: Text,
    pub(super) auto_heading: bool,
    pub(super) copy: super::PageCopy,
    pub(super) default_title: bool,
    pub(super) editable: bool,
    pub(super) deletable: bool,
    access: ResourceAccess,
    actions: ActionState,
    error: Option<ResourceError>,
    /// `heading` 没有 ctx，页头按 mount 存下的语言取文案。
    language: Language,
    pub(super) copyable: CopyableHeading,
    pub(super) relations: EmbeddedRelationsState<R::Id>,
    revealed_secret: Option<OneTimeSecret>,
}

impl<R: ResourceContract> ViewPage<R> {
    pub fn make(resource: R) -> Self {
        Self::with_routes(resource, R::routes())
    }

    /// 关联页面的编辑与删除跳转不能脱离当前父记录。
    pub fn with_routes(resource: R, routes: ResourceRoutes) -> Self {
        let heading = R::label();
        Self {
            location: routes.index(),
            list: routes.index(),
            resource,
            routes,
            id: None,
            record: Value::Null,
            page: ResourcePage::make(heading.clone()).title(heading),
            edit_label: Text::msg("fly-edit"),
            auto_heading: true,
            copy: Default::default(),
            default_title: true,
            editable: true,
            deletable: true,
            access: ResourceAccess::none(),
            actions: ActionState::new(R::actions()),
            error: None,
            language: Language::default(),
            copyable: CopyableHeading::default(),
            relations: EmbeddedRelationsState::default(),
            revealed_secret: None,
        }
    }

    /// 全部取数成功才替换状态，失败时当前记录、权限与动作保持原样，由调用方按错误种类处理。
    async fn load(
        &mut self,
        viewer: &Viewer,
        runner: Option<&dyn ProcedureRunner>,
        id: R::Id,
    ) -> Result<(), ResourceError> {
        let access = authorize(&self.resource, viewer, Some(&id), ResourceOperation::View).await?;
        let record = self.resource.find(viewer, &id).await?;
        self.actions
            .refresh(&self.resource, viewer, runner, [id.to_string()], false)
            .await?;
        self.access = access;
        self.record = self.resource.view_record_value(viewer, &record).await;
        self.id = Some(id);
        self.take_revealed_secret(viewer);
        Ok(())
    }

    fn take_revealed_secret(&mut self, viewer: &Viewer) {
        if let Some(secret) = self
            .resource
            .secret_reveal()
            .and_then(|store| store.take(viewer))
        {
            self.revealed_secret = Some(secret);
        }
    }

    fn fail(&mut self, error: ResourceError) {
        self.access = ResourceAccess::none();
        self.record = Value::Null;
        self.actions.clear();
        self.relations.clear();
        self.revealed_secret = None;
        self.error = Some(error);
    }

    async fn delete(&mut self, ctx: &mut EventCtx<'_>) {
        if !self.deletable
            || !self.resource.supports_delete()
            || !self.access.allows(ResourceOperation::Delete)
        {
            let denied = i18n::text(&ctx, "fly-operation-denied", &[]);
            ctx.notify("warning", denied);
            return;
        }
        let Some(id) = self.id.clone() else {
            return;
        };
        let outcome = self.resource.delete(ctx.viewer(), &id).await;
        match outcome {
            Ok(()) => {
                let resource = R::localized_label(&ctx).into();
                let deleted = i18n::text(&ctx, "fly-deleted", &[("resource", resource)]);
                ctx.notify("success", deleted);
                ctx.navigate(self.list.clone());
            }
            Err(error) => notify_error(ctx, &error),
        }
    }

    fn chrome(&self) -> ResourcePage {
        let mut page = self.page.clone();
        let language = &self.language;
        if self.error.as_ref().is_some_and(ResourceError::is_not_found) {
            page = page.heading(i18n::text(language, "fly-record-not-found", &[]));
        } else if self.auto_heading {
            if !self.record.is_null() {
                let label = R::record_label(&self.record, language);
                page = page.heading(label.clone()).title(label);
            } else if self.error.is_some() {
                // 状态标题归结果页，页头不画（`render_outcome`）；这里的标题只给面包屑当末段，不用裸资源名，那是列表面包屑段的文案。
                let resource = R::localized_label(language).into();
                let heading = i18n::text(
                    &self.language,
                    "fly-view-heading",
                    &[("resource", resource)],
                );
                page = page.heading(heading);
            }
        }
        let Some(id) = &self.id else {
            return page;
        };
        if self.error.is_some() {
            return page;
        }
        if let Some(button) = self.copyable.render(page.current_heading(), language) {
            page = page.status(button);
        }
        let mut header = PageHeader::default();
        if self.editable && self.access.allows(ResourceOperation::Update) {
            header.primary = Some(
                Link::make(
                    i18n::label_closure(&self.edit_label),
                    super::edit_from_view(&self.routes, &id.to_string(), &self.list),
                )
                .color(Color::Primary)
                .skeleton(RouteSkeleton::Form),
            );
        }
        if self.deletable
            && self.resource.supports_delete()
            && self.access.allows(ResourceOperation::Delete)
        {
            let recoverable = self.access.allows(ResourceOperation::Restore);
            header.delete = Some(header_delete(R::localized_label(language), recoverable));
        }
        self.actions.page(page, Some(&id.to_string()), header)
    }
}

impl<R: ResourceContract> LiveComponent for ViewPage<R> {
    /// 取回记录后文档标题与页头同为记录名，标签页能分清打开的是哪一条。
    fn title(&self) -> Option<String> {
        if self.error.as_ref().is_some_and(ResourceError::is_not_found) {
            return Some(i18n::text(&self.language, "fly-record-not-found", &[]));
        }
        if self.auto_heading && !self.record.is_null() {
            return Some(R::record_label(&self.record, &self.language));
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

    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        let raw = self.routes.id_of(ctx).map(str::to_string);
        self.location = super::location(ctx);
        self.list = self.routes.return_to(ctx.query());
        self.language = ctx.language();
        if self.default_title {
            let label = R::localized_label(&ctx);
            self.page = self.page.clone().title(label.clone());
            if self.auto_heading {
                self.page = self.page.clone().heading(label);
            }
        }
        self.page = self.copy.apply(self.page.clone(), &self.language);
        let loaded = match raw.and_then(|raw| raw.parse::<R::Id>().ok()) {
            Some(id) => {
                self.load(ctx.viewer(), runner_of(ctx.procedures()), id)
                    .await
            }
            None => Err(super::missing_id()),
        };
        match loaded {
            Ok(()) => {
                if let Some(id) = self.id.clone() {
                    self.relations.mount(id, ctx).await?;
                }
            }
            Err(error) => self.fail(error),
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
            ResourceOperation::View,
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
            // 权限查询暂时失败只拒绝本次事件，下一个事件重新授权。
            Err(error) if error.is_retryable() => {
                notify_error(ctx, &error);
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
        let ComponentOperation::Call { params, .. } = &event.operation else {
            if !self.relations.is_empty() {
                self.relations.dispatch_event(event, ctx).await?;
            }
            return Ok(());
        };
        if let Some(success) = self
            .actions
            .dispatch(&self.resource, &event, ctx, None)
            .await
        {
            let reload = match self.id.clone() {
                Some(id) if success => {
                    self.load(ctx.viewer(), runner_of(ctx.procedures()), id)
                        .await
                }
                _ => Ok(()),
            };
            match reload {
                Ok(()) => {}
                Err(error) if error.is_retryable() => notify_error(ctx, &error),
                Err(error) => self.fail(error),
            }
            return Ok(());
        }
        if event.target == ACTION_DISMISS_SECRET {
            self.revealed_secret = None;
            return Ok(());
        }
        if event.target == ACTION_DELETE && (params.is_empty() || self.relations.is_empty()) {
            self.delete(ctx).await;
            return Ok(());
        }
        if self.relations.dispatch_event(event.clone(), ctx).await? {
            return Ok(());
        }
        Err(LiveError::not_found(format!(
            "unknown event {}",
            event.target
        )))
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        if let Some(error) = &self.error {
            let back = back_link(R::localized_plural_label(&ctx), self.list.clone());
            let body = ctx.render(failure_view(error, Some(back), self.location.clone()));
            return self.chrome().render_outcome(body);
        }
        let detail = ctx.render(R::detail(&self.record));
        let body = combine_detail_and_relations(detail, self.relations.render(ctx));
        let body = crate::fly::resource::wrap_view_hooks(&self.resource, &ctx, body);
        let body = prepend_secret_reveal(&ctx, self.revealed_secret.as_ref(), body);
        self.chrome().render(&ctx, body)
    }

    fn styles(&self) -> Vec<Style> {
        merge_styles(ResourcePage::styles(), self.relations.styles())
    }
}
