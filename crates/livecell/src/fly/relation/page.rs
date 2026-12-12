use super::Factory;
use crate::fly::resource::hook_bridge;
use crate::fly::{CreatePage, EditPage, ListPage, ResourceContract, ResourceRoutes, ViewPage};
use crate::hooks::HookResourcePageKind;
use crate::sdui::{
    ComponentBox, ComponentEvent, ComponentFuture, EventCtx, Lazy, Link, LiveComponent, LiveError,
    LiveResult, MountCtx, QueryCtx, RenderCtx, RenderSink, ResourcePage, ResultView, Schema,
    SchemaRender, Script, Style,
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
            PageKind::List => ComponentBox::new(ListPage::with_routes(resource, routes)),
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

    fn head(&self) -> Vec<crate::HeadTag> {
        self.inner
            .as_ref()
            .map(|inner| inner.head())
            .unwrap_or_default()
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        match &mut self.inner {
            Some(inner) => inner.event(event, ctx).await,
            None => Ok(()),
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

    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        match &self.inner {
            Some(inner) => {
                let ctx = hook_bridge::with_parent_id(ctx, self.parent_id.as_deref());
                inner.render(ctx, sink);
            }
            None => {
                let slug = hook_bridge::resource_slug::<R>();
                let ctx = hook_bridge::error_ctx(ctx, &slug, self.kind.into(), Some(404));
                // 父记录参数解析不了，上一级只能是父资源的列表：父记录段之前的路径。
                let owner = format!("/{{{}}}", self.owner_param);
                let list = match self.routes.base().split_once(&owner) {
                    Some((list, _)) if !list.is_empty() => list.to_string(),
                    _ => "/".to_string(),
                };
                ResourcePage::make(R::localized_plural_label(&ctx)).render_outcome(
                    &ctx,
                    Lazy(|s: &mut crate::RenderSink<'_>| {
                        let missing = ResultView::not_found()
                            .title(crate::fly::i18n::msg("fly-record-not-found"))
                            .subtitle(crate::fly::i18n::msg("fly-record-id-missing"))
                            .extra(
                                Schema::new().component(
                                    Link::make(crate::fly::i18n::msg("fly-back-up"), list.clone())
                                        .skeleton(crate::sdui::RouteSkeleton::List)
                                        .button(),
                                ),
                            );
                        ctx.render(missing, s);
                    }),
                    sink,
                );
            }
        }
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
