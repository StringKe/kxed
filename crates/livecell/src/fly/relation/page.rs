use super::Factory;
use crate::fly::resource::hook_bridge;
use crate::fly::{CreatePage, EditPage, ListPage, ResourceContract, ResourceRoutes, ViewPage};
use crate::hooks::HookResourcePageKind;
use crate::sdui::{
    ComponentBox, ComponentEvent, ComponentFuture, EventCtx, Lazy, Link, LiveComponent, LiveError,
    LiveResult, MountCtx, QueryCtx, RenderCtx, RenderSsr, ResourcePage, ResultView, Schema,
    SchemaRender, Script, StreamItem, StreamSpec, Style, TopicMessage, Viewer,
};
use serde_json::Value;
use std::future::Future;
use std::str::FromStr;

#[derive(Clone, Copy)]
pub(crate) enum PageKind {
    List,
    Create,
    View,
    Edit,
}

impl From<PageKind> for HookResourcePageKind {
    fn from(kind: PageKind) -> Self {
        match kind {
            PageKind::List => Self::List,
            PageKind::Create => Self::Create,
            PageKind::View => Self::View,
            PageKind::Edit => Self::Edit,
        }
    }
}

pub(crate) struct BoundPage<O, R> {
    routes: ResourceRoutes,
    owner_param: String,
    factory: Factory<O, R>,
    kind: PageKind,
    parent_id: Option<String>,
    inner: Option<ComponentBox>,
}

impl<O, R> BoundPage<O, R> {
    pub(crate) fn new(
        routes: ResourceRoutes,
        owner_param: String,
        factory: Factory<O, R>,
        kind: PageKind,
    ) -> Self {
        Self {
            routes,
            owner_param,
            factory,
            kind,
            parent_id: None,
            inner: None,
        }
    }
}

impl<O, R> LiveComponent for BoundPage<O, R>
where
    O: FromStr + Send + 'static,
    R: ResourceContract,
{
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        let raw_owner = ctx.param(&self.owner_param).map(str::to_string);
        let owner = raw_owner.as_deref().and_then(|raw| raw.parse::<O>().ok());
        let Some((owner, routes)) = owner.zip(self.routes.bind(ctx)) else {
            return Ok(());
        };
        self.parent_id = raw_owner;
        let resource = (self.factory)(owner);
        let mut inner = match self.kind {
            PageKind::List => ComponentBox::new(ListPage::with_routes(resource, routes).nested()),
            PageKind::Create => ComponentBox::new(CreatePage::with_routes(resource, routes)),
            PageKind::View => ComponentBox::new(ViewPage::with_routes(resource, routes)),
            PageKind::Edit => ComponentBox::new(EditPage::with_routes(resource, routes)),
        };
        inner.mount(ctx).await?;
        self.inner = Some(inner);
        Ok(())
    }

    /// 父记录参数解析不了时渲染的是「记录不存在」结果页，状态是真实的 404。
    fn status(&self) -> Option<u16> {
        match &self.inner {
            Some(inner) => inner.status(),
            None => Some(404),
        }
    }

    fn title(&self) -> Option<String> {
        self.inner
            .as_ref()
            .and_then(|inner| inner.title())
            .or_else(|| Some(R::plural_label()))
    }

    fn heading(&self) -> Option<String> {
        self.inner
            .as_ref()
            .and_then(|inner| inner.heading())
            .or_else(|| Some(R::plural_label()))
    }

    fn subheading(&self) -> Option<String> {
        self.inner.as_ref().and_then(|inner| inner.subheading())
    }

    /// `EditPage::parent_label` 返回的是子记录本身的名称，不是关联页的父记录名称；
    /// 关联页的面包屑中段指向父记录详情，因此编辑页不拿子记录名覆盖父记录段。
    fn parent_label(&self) -> Option<String> {
        if matches!(self.kind, PageKind::Edit) {
            return None;
        }
        self.inner.as_ref().and_then(ComponentBox::parent_label)
    }

    fn breadcrumb_label(&self) -> Option<String> {
        self.inner.as_ref().and_then(ComponentBox::breadcrumb_label)
    }

    fn head(&self) -> Vec<crate::HeadTag> {
        self.inner
            .as_ref()
            .map(|inner| inner.head())
            .unwrap_or_default()
    }

    fn push_transport(&self) -> Option<crate::PushTransport> {
        self.inner.as_ref().and_then(ComponentBox::push_transport)
    }

    fn should_clear_on_forbidden_event(&self) -> bool {
        self.inner
            .as_ref()
            .is_some_and(ComponentBox::should_clear_on_forbidden_event)
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        match &mut self.inner {
            Some(inner) => inner.event(event, ctx).await,
            None => Ok(()),
        }
    }

    async fn info(&mut self, message: &TopicMessage, ctx: &mut EventCtx<'_>) -> LiveResult {
        match &mut self.inner {
            Some(inner) => inner.info(message, ctx).await,
            None => {
                ctx.skip_render();
                Ok(())
            }
        }
    }

    fn streams(&self) -> Vec<StreamSpec> {
        self.inner
            .as_ref()
            .map(ComponentBox::streams)
            .unwrap_or_default()
    }

    async fn on_stream(&mut self, item: StreamItem, ctx: &mut EventCtx<'_>) -> LiveResult {
        match &mut self.inner {
            Some(inner) => inner.on_stream(item, ctx).await,
            None => {
                ctx.skip_render();
                Ok(())
            }
        }
    }

    async fn authorize_query(&mut self, viewer: &Viewer) -> LiveResult {
        match &mut self.inner {
            Some(inner) => inner.authorize_query(viewer).await,
            None => Err(LiveError::not_found("Record id is missing")),
        }
    }

    /// 不写成 `async fn`：查询 future 只借内层组件，借整个外层页面会要求它可跨线程共享。
    fn query<'a>(
        &'a self,
        event: ComponentEvent,
        ctx: &'a mut QueryCtx<'_>,
    ) -> impl Future<Output = LiveResult> + Send {
        let future: ComponentFuture<'a> = match &self.inner {
            Some(inner) => inner.query(event, ctx),
            None => Box::pin(async { Err(LiveError::not_found("Record id is missing")) }),
        };
        future
    }

    fn render<'a>(&'a self, ctx: RenderCtx<'a>) -> impl RenderSsr + 'a {
        Lazy::new(move |sink| {
            if let Some(inner) = &self.inner {
                let ctx = hook_bridge::with_parent_id(ctx, self.parent_id.as_deref());
                inner.render(ctx, sink);
                return;
            }
            let slug = hook_bridge::resource_slug::<R>();
            let ctx = hook_bridge::error_ctx(ctx, &slug, self.kind.into(), Some(404));
            // 父记录参数解析不了，上一级只能是父资源的列表：父记录段之前的路径。
            let owner = format!("/{{{}}}", self.owner_param);
            let list = match self.routes.base().split_once(&owner) {
                Some((list, _)) if !list.is_empty() => list.to_string(),
                _ => "/".to_string(),
            };
            let missing = ResultView::not_found()
                .title(crate::fly::i18n::msg("fly-record-not-found"))
                .subtitle(crate::fly::i18n::msg("fly-record-id-missing"))
                .request_id()
                .extra(
                    Schema::new().component(
                        Link::make(crate::fly::i18n::msg("fly-back-up"), list)
                            .skeleton(crate::sdui::RouteSkeleton::List)
                            .variant_default(),
                    ),
                );
            let page = ResourcePage::make(R::localized_plural_label(&ctx));
            sink.render(page.render_outcome(ctx, ctx.render(missing)));
        })
    }

    fn schema_state(&self) -> Value {
        self.inner
            .as_ref()
            .map_or(Value::Null, |inner| inner.schema_state())
    }

    fn styles(&self) -> Vec<Style> {
        self.inner
            .as_ref()
            .map_or_else(ResourcePage::styles, |inner| inner.styles())
    }

    fn scripts(&self) -> Vec<Script> {
        self.inner
            .as_ref()
            .map_or_else(Vec::new, |inner| inner.scripts())
    }

    async fn drop_component(&mut self) -> LiveResult {
        match &mut self.inner {
            Some(inner) => inner.drop_component().await,
            None => Ok(()),
        }
    }
}

#[cfg(test)]
#[path = "page_tests.rs"]
mod page_tests;
