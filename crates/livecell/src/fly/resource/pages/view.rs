//! 详情页：按 URL 里的 id 取回记录，渲染成只读 Infolist。这一页不写状态，记录每次 mount 重新取回。

use super::view_extras::{CopyableHeading, merge_styles, render_view_ready};
use super::view_refresh::SchemaStateFn;
use super::{record_trail, runner_of};
use crate::fly::i18n;
use crate::fly::refresh::RefreshDriver;
use crate::fly::resource::embedded_relations::EmbeddedRelationsState;
use crate::fly::resource::feedback::header_delete;
use crate::fly::resource::view_content::ViewContentState;
use crate::fly::resource::{
    ACTION_DELETE, ACTION_DISMISS_FEEDBACK, ACTION_DISMISS_SECRET, OneTimeSecret, PageFeedback,
    ResourceAccess, ResourceContract, ResourceError, ResourceOperation, ResourcePage,
    ResourceRoutes,
    access::authorize,
    actions::{ActionState, PageHeader, collect_detail_actions},
};
use crate::runtime::TopicMessage;
use crate::sdui::actions::Link;
use crate::sdui::{
    ComponentEvent, ComponentOperation, EventCtx, Language, LiveComponent, LiveError, LiveResult,
    MountCtx, RenderCtx, RenderSsr, StreamItem, StreamSpec, Style, Text, Variant,
};
use serde_json::Value;

pub struct ViewPage<R: ResourceContract> {
    pub(super) resource: R,
    routes: ResourceRoutes,
    pub(super) location: String,
    /// 回列表的地址，带着进入本页前列表的筛选、排序与分页。
    pub(super) list: String,
    pub(super) id: Option<R::Id>,
    pub(super) record: Value,
    pub(super) trail: Vec<record_trail::Stamp>,
    pub(super) page: ResourcePage,
    pub(super) edit_label: Text,
    pub(super) auto_heading: bool,
    pub(super) copy: super::PageCopy,
    pub(super) default_title: bool,
    pub(super) editable: bool,
    pub(super) deletable: bool,
    pub(super) access: ResourceAccess,
    pub(super) actions: ActionState,
    pub(super) error: Option<ResourceError>,
    /// `heading` 没有 ctx，页头按 mount 存下的语言取文案。
    pub(super) language: Language,
    pub(super) copyable: CopyableHeading,
    pub(super) relations: EmbeddedRelationsState<R::Id>,
    pub(super) view_content: ViewContentState<R::Id>,
    pub(super) revealed_secret: Option<OneTimeSecret>,
    pub(super) feedback: PageFeedback,
    pub(super) slots: Option<crate::fly::resource::page_slots::PageSlotsFn>,
    pub(super) refresh: RefreshDriver,
    pub(super) explicit_refresh: bool,
    pub(super) schema_state_fn: Option<SchemaStateFn>,
}

impl<R: ResourceContract> ViewPage<R> {
    pub fn make(resource: R) -> Self {
        Self::with_routes(resource, R::routes())
    }

    /// 关联页面的编辑与删除跳转不能脱离当前父记录。
    pub fn with_routes(resource: R, routes: ResourceRoutes) -> Self {
        let heading = R::label();
        let mut actions =
            ActionState::with_extra(resource.actions(), collect_detail_actions::<R>());
        actions.merge_actions(crate::fly::resource::page_slots::probe_slot_actions(|c| {
            resource.view_slots(c)
        }));
        Self {
            location: routes.index(),
            list: routes.index(),
            resource,
            routes,
            id: None,
            record: Value::Null,
            trail: Vec::new(),
            page: ResourcePage::make(heading.clone()).title(heading),
            edit_label: Text::msg("fly-edit"),
            auto_heading: true,
            copy: Default::default(),
            default_title: true,
            editable: true,
            deletable: true,
            access: ResourceAccess::none(),
            actions,
            error: None,
            language: Language::default(),
            copyable: CopyableHeading::default(),
            relations: EmbeddedRelationsState::default(),
            view_content: ViewContentState::default(),
            revealed_secret: None,
            feedback: PageFeedback::default(),
            slots: None,
            refresh: RefreshDriver::default(),
            explicit_refresh: false,
            schema_state_fn: None,
        }
    }

    pub(super) fn chrome(&self) -> ResourcePage {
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
        let Some(id) = self.id.as_ref().filter(|_| self.error.is_none()) else {
            return page;
        };
        let copy = self.copyable.render(page.current_heading(), language);
        page = R::record_heading(&self.record, language).apply(page, copy);
        if let Some(line) = record_trail::line::<R>(&self.trail, &self.record, language) {
            page = page.trail(line);
        }
        let mut header = PageHeader::default();
        if self.editable && self.access.allows(ResourceOperation::Update) {
            header.primary = Some(
                Link::make(
                    i18n::label_closure(&self.edit_label),
                    super::edit_from_view(&self.routes, &id.to_string(), &self.list),
                )
                .variant(Variant::Default)
                .skeleton(self.routes.skeletons().record(true)),
            );
        }
        if self.deletable
            && self.resource.supports_delete()
            && self.access.allows(ResourceOperation::Delete)
        {
            let recoverable = self.access.allows(ResourceOperation::Restore);
            header.delete = Some(header_delete(R::localized_label(language), recoverable));
        }
        self.actions
            .page(page, Some((&id.to_string(), &self.record)), header)
    }
}

impl<R: ResourceContract> LiveComponent for ViewPage<R> {
    /// 取回记录后文档标题与页头同为记录名，标签页能分清打开的是哪一条。
    fn title(&self) -> Option<String> {
        if let Some(error) = &self.error {
            return Some(i18n::text(&self.language, error.status_heading(), &[]));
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
        self.chrome().current_subheading().map(str::to_string)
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
                self.take_revealed_secret(ctx.viewer());
                self.take_operation_feedback(ctx.viewer());
                if let Some(id) = self.id.clone() {
                    self.mount_refresh(&id, ctx);
                    self.mount_children(id, ctx).await?;
                }
            }
            Err(error) => {
                self.clear_pending_feedback(ctx.viewer());
                self.fail(error);
            }
        }
        let attempt = super::denied_mount(ctx, &self.routes);
        super::report_denied_mount::<R>(attempt, self.error.as_ref(), "view").await;
        super::mount_outcome(ctx, self.error.as_ref())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if self.error.is_some() {
            return Ok(());
        }
        let id = self.id.as_ref();
        match authorize(&self.resource, ctx.viewer(), id, ResourceOperation::View).await {
            Ok(access) => self.access = access,
            // 权限查询暂时失败只拒绝本次事件，下一个事件重新授权。
            Err(error) => {
                self.actions.keep_modal(&event, &error, ctx);
                self.report_error(ctx, error);
                return Ok(());
            }
        }
        if self.actions.apply(&event, ctx).await {
            self.flush_deferred_refresh(ctx).await?;
            return Ok(());
        }
        let ComponentOperation::Call { params, .. } = &event.operation else {
            self.dispatch_child_update(event, ctx).await?;
            self.flush_deferred_refresh(ctx).await?;
            return Ok(());
        };
        if let Some(mutates) = self.dispatch_child_call(&event, ctx).await? {
            if let Some(id) = mutates.then(|| self.id.clone()).flatten() {
                match self
                    .load(ctx.viewer(), runner_of(ctx.procedures()), id)
                    .await
                {
                    Ok(()) => {
                        self.note_mutation_reloaded();
                        self.sync_view_content_after_reload();
                    }
                    Err(err) => self.report_error(ctx, err),
                }
            } else {
                self.flush_deferred_refresh(ctx).await?;
            }
            return Ok(());
        }
        if event.target == ACTION_DISMISS_FEEDBACK {
            self.feedback.dismiss(params);
            return Ok(());
        }
        let ids = self.id.iter().map(ToString::to_string);
        let procedures = runner_of(ctx.procedures());
        if let Err(err) = self
            .actions
            .refresh(&self.resource, ctx.viewer(), procedures, ids, false)
            .await
        {
            self.actions.keep_modal(&event, &err, ctx);
            self.report_error(ctx, err);
            return Ok(());
        }
        if let Some(success) = self
            .actions
            .dispatch(&self.resource, &event, ctx, None)
            .await
        {
            if let Some(id) = success.then(|| self.id.clone()).flatten() {
                self.take_revealed_secret(ctx.viewer());
                self.take_operation_feedback(ctx.viewer());
                match self
                    .load(ctx.viewer(), runner_of(ctx.procedures()), id)
                    .await
                {
                    Ok(()) => {
                        self.note_mutation_reloaded();
                        self.refresh_children_after_parent_mutation(ctx).await?;
                    }
                    Err(err) => self.report_error(ctx, err),
                }
            } else if !success {
                self.clear_pending_feedback(ctx.viewer());
                self.flush_deferred_refresh(ctx).await?;
            }
            return Ok(());
        }
        if event.target == ACTION_DISMISS_SECRET {
            self.revealed_secret = None;
            return Ok(());
        }
        if event.target == ACTION_DELETE
            && (params.is_empty() || (self.relations.is_empty() && !self.view_content.is_active()))
        {
            self.delete(ctx).await;
            return Ok(());
        }
        if !self.view_content.is_active()
            && self.relations.dispatch_event(event.clone(), ctx).await?
        {
            return Ok(());
        }
        Err(LiveError::not_found(format!(
            "unknown event {}",
            event.target
        )))
    }

    async fn info(&mut self, message: &TopicMessage, ctx: &mut EventCtx<'_>) -> LiveResult {
        self.view_info(message, ctx).await
    }

    fn streams(&self) -> Vec<StreamSpec> {
        self.view_streams()
    }

    async fn on_stream(&mut self, item: StreamItem, ctx: &mut EventCtx<'_>) -> LiveResult {
        self.view_on_stream(item, ctx).await
    }

    fn schema_state(&self) -> Value {
        self.view_schema_state()
    }

    fn render<'a>(&'a self, ctx: RenderCtx<'a>) -> impl RenderSsr + 'a {
        crate::fly::resource::hook_bridge::page::<R>(
            ctx,
            crate::hooks::HookResourcePageKind::View,
            self.error.as_ref(),
            || (self.chrome(), self.list.clone(), self.location.clone()),
            |ctx, sink| render_view_ready(self, ctx, sink),
        )
    }

    fn styles(&self) -> Vec<Style> {
        let extra = match self.view_content.is_active() {
            true => self.view_content.styles(),
            false => self.relations.styles(),
        };
        merge_styles(ResourcePage::styles(), extra)
    }
}
