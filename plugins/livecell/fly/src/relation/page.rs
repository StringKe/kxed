use super::Factory;
use crate::{CreatePage, EditPage, ListPage, ResourceContract, ResourceRoutes, ViewPage};
use kxed_livecell_sdui::{
    ComponentBox, ComponentEvent, ComponentFuture, EventContext, Html, LiveComponent, LiveError,
    LiveResult, MountContext, QueryContext, RenderContext, ResourcePage, ResultView, SchemaRender,
    Script, Style,
};
use serde_json::Value;
use std::future::Future;
use std::str::FromStr;

#[derive(Clone, Copy)]
pub(super) enum PageKind {
    List,
    Create,
    View,
    Edit,
}

pub(super) struct BoundPage<O, R> {
    routes: ResourceRoutes,
    owner_param: String,
    factory: Factory<O, R>,
    kind: PageKind,
    inner: Option<ComponentBox>,
}

impl<O, R> BoundPage<O, R> {
    pub(super) fn new(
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
            inner: None,
        }
    }
}

impl<O, R> LiveComponent for BoundPage<O, R>
where
    O: FromStr + Send + 'static,
    R: ResourceContract,
{
    async fn mount(&mut self, context: &mut MountContext<'_>) -> LiveResult {
        let owner = context
            .param(&self.owner_param)
            .and_then(|raw| raw.parse::<O>().ok());
        let Some((owner, routes)) = owner.zip(self.routes.bind(context)) else {
            return Ok(());
        };
        let resource = (self.factory)(owner);
        let mut inner = match self.kind {
            PageKind::List => ComponentBox::new(ListPage::with_routes(resource, routes)),
            PageKind::Create => ComponentBox::new(CreatePage::with_routes(resource, routes)),
            PageKind::View => ComponentBox::new(ViewPage::with_routes(resource, routes)),
            PageKind::Edit => ComponentBox::new(EditPage::with_routes(resource, routes)),
        };
        inner.mount(context).await?;
        self.inner = Some(inner);
        Ok(())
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

    async fn event(&mut self, event: ComponentEvent, context: &mut EventContext<'_>) -> LiveResult {
        match &mut self.inner {
            Some(inner) => inner.event(event, context).await,
            None => Ok(()),
        }
    }

    /// 不写成 `async fn`：查询 future 只借内层组件，借整个外层页面会要求它可跨线程共享。
    fn query<'a>(
        &'a self,
        event: ComponentEvent,
        context: &'a mut QueryContext<'_>,
    ) -> impl Future<Output = LiveResult> + Send {
        let future: ComponentFuture<'a> = match &self.inner {
            Some(inner) => inner.query(event, context),
            None => Box::pin(async { Err(LiveError::not_found("Record id is missing")) }),
        };
        future
    }

    fn render(&self, context: RenderContext<'_>) -> Html {
        match &self.inner {
            Some(inner) => inner.render(context),
            None => {
                let missing = ResultView::not_found()
                    .title(crate::i18n::msg("fly-record-not-found"))
                    .subtitle(crate::i18n::msg("fly-record-id-missing"));
                ResourcePage::new(R::plural_label()).render(&context, context.render(missing))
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
