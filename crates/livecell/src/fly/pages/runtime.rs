//! `FlyPage<P>` 运行时适配器：为任意 `PageContract` 托管实时鉴权、错误页、
//! 页头 `ResourcePage` + `PageActions`、状态聚合与生命周期。

use super::runtime_refresh::mount_outcome;
use super::{PageBody, PageContract, PageState, PageWorkbench};
use crate::fly::RefreshPolicy;
use crate::fly::i18n;
use crate::fly::parts::PageActions;
use crate::fly::refresh::RefreshDriver;
use crate::fly::resource::feedback::{failure_view, notify_error};
use crate::fly::resource::{ResourceError, ResourceErrorKind};
use crate::sdui::{
    ComponentEvent, ComponentOperation, EventCtx, HeadTag, Language, Lazy, LiveComponent,
    LiveError, LiveResult, MountCtx, ProcedureRunner, QueryCtx, RenderCtx, RenderSsr, ResourcePage,
    SchemaRender, Script, StreamItem, StreamSpec, Style, TopicMessage, Viewer,
};
use serde_json::Value;

/// 将 `PageContract` 适配为 `LiveComponent` 的一等公民页面容器。
pub struct FlyPage<P: PageContract> {
    pub(super) page: P,
    pub(super) actions: PageActions,
    pub(super) workbench: PageWorkbench<P>,
    pub(super) refresh: RefreshDriver,
    pub(super) error: Option<ResourceError>,
    location: String,
    language: Language,
}

impl<P: PageContract> FlyPage<P> {
    pub fn new(page: P) -> Self {
        let actions = PageActions::new(page.actions());
        let mut workbench = PageWorkbench::new();
        page.configure(&mut workbench);
        let refresh = RefreshDriver::new(page.refresh_policy());
        Self {
            page,
            actions,
            workbench,
            refresh,
            error: None,
            location: String::new(),
            language: Language::default(),
        }
    }

    pub fn refresh_policy(mut self, policy: RefreshPolicy) -> Self {
        self.refresh = RefreshDriver::new(Some(policy));
        self
    }

    pub fn workbench(&self) -> &PageWorkbench<P> {
        &self.workbench
    }

    pub fn inner(&self) -> &P {
        &self.page
    }

    pub fn inner_mut(&mut self) -> &mut P {
        &mut self.page
    }

    pub fn page_actions(&self) -> &PageActions {
        &self.actions
    }

    pub fn error(&self) -> Option<&ResourceError> {
        self.error.as_ref()
    }

    pub(super) fn fail_terminal(&mut self, error: ResourceError) {
        self.workbench.clear();
        self.page.clear_state();
        self.actions.clear();
        self.error = Some(error);
    }

    pub(super) async fn check_access(&self, viewer: &Viewer) -> Result<(), ResourceError> {
        match self.page.allows(viewer).await {
            Ok(true) => Ok(()),
            Ok(false) => Err(ResourceError::operation(ResourceErrorKind::Denied)),
            Err(error) => Err(error),
        }
    }

    pub(super) async fn refresh_actions(
        &mut self,
        viewer: &Viewer,
        runner: Option<&dyn ProcedureRunner>,
    ) -> Result<(), ResourceError> {
        if self.actions.is_empty() {
            return Ok(());
        }
        let page = &self.page;
        self.actions
            .refresh(viewer, runner, |name| {
                let name = name.to_owned();
                async move { page.authorize_action(viewer, &name).await }
            })
            .await
    }

    pub(super) fn handle_runtime_error(
        &mut self,
        error: ResourceError,
        ctx: &mut EventCtx<'_>,
    ) -> LiveResult {
        if error.kind() == ResourceErrorKind::Denied {
            self.fail_terminal(error.clone());
            return Err(LiveError::from(error));
        }
        if error.is_retryable() {
            notify_error(ctx, &error);
            return Err(LiveError::from(error));
        }
        notify_error(ctx, &error);
        Ok(())
    }

    fn chrome(&self, ctx: &RenderCtx<'_>) -> ResourcePage {
        let mut page =
            ResourcePage::make(self.page.heading(ctx)).title(self.page.document_title(ctx));
        if let Some(subheading) = self.page.subheading(ctx) {
            page = page.subheading(subheading);
        }
        if let Some(status) = self.page.header_status(ctx) {
            page = page.status(status);
        }
        for text in self.page.header_meta(ctx) {
            page = page.meta(text);
        }
        if let Some(help) = self.page.help_action(ctx) {
            page = page.action(help);
        }
        self.actions
            .apply_to_page_with(page, self.page.query_link_table())
    }
}

impl<P: PageContract> LiveComponent for FlyPage<P> {
    fn title(&self) -> Option<String> {
        if let Some(error) = &self.error {
            return Some(i18n::text(&self.language, error.status_heading(), &[]));
        }
        Some(self.page.document_title(&self.language))
    }

    fn heading(&self) -> Option<String> {
        if let Some(error) = &self.error {
            return Some(i18n::text(&self.language, error.status_heading(), &[]));
        }
        Some(self.page.heading(&self.language))
    }

    fn subheading(&self) -> Option<String> {
        if self.error.is_some() {
            return None;
        }
        self.page.subheading(&self.language)
    }

    fn status(&self) -> Option<u16> {
        self.error.as_ref().and_then(ResourceError::page_status)
    }

    fn head(&self) -> Vec<HeadTag> {
        if self.error.is_some() {
            return Vec::new();
        }
        self.page.head()
    }

    fn should_clear_on_forbidden_event(&self) -> bool {
        self.page.should_clear_on_forbidden_event()
    }

    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.language = ctx.language();
        self.location = match ctx.query() {
            Some(query) if !query.is_empty() => format!("{}?{query}", ctx.path()),
            _ => ctx.path().to_owned(),
        };
        self.error = None;
        if let Err(error) = self.check_access(ctx.viewer()).await {
            self.fail_terminal(error);
            return mount_outcome(ctx, self.error.as_ref());
        }
        if let Err(error) = self.page.mount(ctx).await {
            self.fail_terminal(error);
            return mount_outcome(ctx, self.error.as_ref());
        }
        if !self.workbench.is_empty()
            && let Err(error) = self.workbench.mount_parts(&mut self.page, ctx).await
        {
            self.fail_terminal(error);
            return mount_outcome(ctx, self.error.as_ref());
        }
        self.actions = PageActions::new(self.page.actions());
        let runner = ctx.procedures().ok().map(|p| p.runner());
        if let Err(error) = self.refresh_actions(ctx.viewer(), runner).await {
            self.fail_terminal(error);
            return mount_outcome(ctx, self.error.as_ref());
        }
        self.refresh.mount(ctx);
        Ok(())
    }

    async fn info(&mut self, message: &TopicMessage, ctx: &mut EventCtx<'_>) -> LiveResult {
        self.dispatch_info(message, ctx).await
    }

    fn streams(&self) -> Vec<StreamSpec> {
        self.collect_streams()
    }

    async fn on_stream(&mut self, item: StreamItem, ctx: &mut EventCtx<'_>) -> LiveResult {
        self.dispatch_stream(item, ctx).await
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if let Some(error) = &self.error {
            if error.kind() == ResourceErrorKind::Denied {
                return Err(LiveError::from(error.clone()));
            }
            return Ok(());
        }
        if let Err(error) = self.check_access(ctx.viewer()).await {
            if error.is_retryable() {
                notify_error(ctx, &error);
            } else {
                self.fail_terminal(error.clone());
            }
            return Err(LiveError::from(error));
        }
        if self.actions.apply(&event, ctx) {
            return Ok(());
        }
        let is_call = matches!(event.operation, ComponentOperation::Call { .. });
        if let Some(outcome) = self.dispatch_page_action(&event, ctx).await {
            return outcome;
        }
        let handled_by_workbench = if self.workbench.is_empty() {
            false
        } else {
            match self
                .workbench
                .dispatch_event(&mut self.page, &event, ctx)
                .await
            {
                Ok(handled) => handled,
                Err(error) => return self.handle_runtime_error(error, ctx),
            }
        };
        if !handled_by_workbench && let Err(error) = self.page.event(event, ctx).await {
            return self.handle_runtime_error(error, ctx);
        }
        if is_call && !self.actions.is_empty() {
            let runner = ctx.procedures().ok().map(|p| p.runner());
            if let Err(error) = self.refresh_actions(ctx.viewer(), runner).await {
                return self.handle_runtime_error(error, ctx);
            }
        }
        Ok(())
    }

    async fn authorize_query(&mut self, viewer: &Viewer) -> LiveResult {
        if let Some(error) = &self.error {
            return Err(LiveError::from(error.clone()));
        }
        if let Err(error) = self.check_access(viewer).await {
            if !error.is_retryable() {
                self.fail_terminal(error.clone());
            }
            return Err(LiveError::from(error));
        }
        Ok(())
    }

    async fn query(&self, event: ComponentEvent, ctx: &mut QueryCtx<'_>) -> LiveResult {
        self.page.query(event, ctx).await
    }

    fn render<'a>(&'a self, ctx: RenderCtx<'a>) -> impl RenderSsr + 'a {
        Lazy::new(move |sink| {
            if let Some(error) = &self.error {
                let err_ctx = match ctx.hook_runtime() {
                    Some(rt) => ctx.with_hook_ambient(
                        rt.ambient()
                            .with_status_code(error.page_status())
                            .with_inner_page(true),
                    ),
                    None => ctx,
                };
                let title = i18n::text(&err_ctx, error.status_heading(), &[]);
                let page = ResourcePage::make(title.clone()).title(title);
                let view = failure_view(error, None, self.location.clone(), true);
                sink.render(page.render_outcome(err_ctx, err_ctx.render(view)));
                return;
            }
            let page = self.chrome(&ctx);
            let view = (!self.workbench.is_empty()).then(|| self.workbench.view(&self.page));
            let body = Lazy::new(|inner_sink| {
                let parts = view
                    .as_ref()
                    .map(|v| v as &dyn super::workbench::WorkbenchParts);
                let mut builder = PageBody::new(
                    ctx,
                    parts,
                    self.page.query_link_table(),
                    inner_sink.emit_anchors,
                );
                self.page.render(&mut builder);
                builder.finish_into(inner_sink);
            });
            sink.render(page.render(ctx, body));
        })
    }

    fn schema_state(&self) -> Value {
        if self.error.is_some() {
            return Value::Null;
        }
        let mut state = PageState::new();
        self.workbench.collect_schema_state(&mut state);
        self.page.schema_state(&mut state);
        state.finish()
    }

    fn styles(&self) -> Vec<Style> {
        let mut styles = ResourcePage::styles();
        styles.extend(self.page.styles());
        styles
    }

    fn scripts(&self) -> Vec<Script> {
        self.page.scripts()
    }

    async fn drop_component(&mut self) -> LiveResult {
        self.workbench.clear();
        self.page.clear_state();
        self.actions.clear();
        Ok(())
    }
}
