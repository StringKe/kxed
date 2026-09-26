use super::{navigation, Factory, Shared};
use kxed_livecell_sdui::elements::{HtmlDiv, ToHtml};
use kxed_livecell_sdui::{
    page_message, Breadcrumb, ComponentEvent, ComponentFuture, EventContext, Html, LiveComponent,
    MountContext, PanelLayout, QueryContext, RenderContext, ResolvedNavigation, SchemaRender,
    Script, Style, Viewer,
};
use serde_json::Value;
use std::sync::Arc;

pub(super) struct PanelPage {
    shared: Arc<Shared>,
    factory: Factory,
    inner: Option<Box<dyn LiveComponent>>,
    path: String,
    tenant: Option<String>,
    entries: Vec<navigation::BoundNavigation>,
    navigation: ResolvedNavigation,
}

impl PanelPage {
    pub(super) fn new(shared: Arc<Shared>, factory: Factory) -> Self {
        Self {
            shared,
            factory,
            inner: None,
            path: String::new(),
            tenant: None,
            entries: Vec::new(),
            navigation: ResolvedNavigation::default(),
        }
    }

    fn tenant_matches(&self, viewer: &Viewer) -> bool {
        self.shared.tenant_parameter.is_none()
            || self
                .tenant
                .as_deref()
                .is_some_and(|tenant| viewer.tenant() == Some(tenant))
    }

    async fn clear(&mut self) -> Result<(), String> {
        self.navigation = ResolvedNavigation::default();
        if let Some(mut inner) = self.inner.take() {
            inner.drop_component().await?;
        }
        Ok(())
    }
}

impl LiveComponent for PanelPage {
    fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        Box::pin(async move {
            self.path = context.path().to_string();
            self.tenant = self
                .shared
                .tenant_parameter
                .as_ref()
                .and_then(|name| context.param(name))
                .map(str::to_string);
            if !self.tenant_matches(context.viewer())
                || !self
                    .shared
                    .access
                    .allows(&self.shared.id, context.viewer(), &self.path)
                    .await?
            {
                context.deny_access();
                return Ok(());
            }
            self.entries = navigation::bind(&self.shared, context);
            self.navigation =
                navigation::resolve(&self.shared, &self.entries, context.viewer(), &self.path)
                    .await?;
            let mut inner = (self.factory)(context)?;
            if let Err(error) = inner.mount(context).await {
                inner.drop_component().await?;
                return Err(error);
            }
            self.inner = Some(inner);
            Ok(())
        })
    }

    fn title(&self) -> Option<String> {
        self.inner.as_ref().and_then(|inner| inner.title())
    }

    fn heading(&self) -> Option<String> {
        self.inner.as_ref().and_then(|inner| inner.heading())
    }

    fn subheading(&self) -> Option<String> {
        self.inner.as_ref().and_then(|inner| inner.subheading())
    }

    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move {
            // 权限查询失败只拒绝本次事件并保留内层页面，明确拒绝才清空。
            let allowed = self.tenant_matches(context.viewer())
                && self
                    .shared
                    .access
                    .allows(&self.shared.id, context.viewer(), &self.path)
                    .await?;
            if !allowed {
                self.clear().await?;
                context.render_page();
                return Ok(());
            }
            self.navigation =
                navigation::resolve(&self.shared, &self.entries, context.viewer(), &self.path)
                    .await?;
            match &mut self.inner {
                Some(inner) => inner.event(event, context).await,
                None => Ok(()),
            }
        })
    }

    fn authorize_query<'a>(
        &'a mut self,
        viewer: &'a Viewer,
    ) -> ComponentFuture<'a, Result<bool, String>> {
        Box::pin(async move {
            let allowed = self.tenant_matches(viewer)
                && self
                    .shared
                    .access
                    .allows(&self.shared.id, viewer, &self.path)
                    .await?;
            if !allowed {
                self.clear().await?;
                return Ok(false);
            }
            match &mut self.inner {
                Some(inner) => inner.authorize_query(viewer).await,
                None => Ok(false),
            }
        })
    }

    fn query<'a>(
        &'a self,
        event: ComponentEvent,
        context: &'a mut QueryContext<'_>,
    ) -> ComponentFuture<'a> {
        match &self.inner {
            Some(inner) => inner.query(event, context),
            None => Box::pin(async { Err("Panel access denied".to_string()) }),
        }
    }

    fn render(&self, context: RenderContext<'_>) -> Html {
        let content = self.inner.as_ref().map_or_else(
            || page_message("Panel access denied"),
            |inner| inner.render(context),
        );
        let breadcrumb = Breadcrumb::from_navigation(&self.navigation);
        let mut layout = PanelLayout::make()
            .brand(self.shared.brand.clone())
            .navigation(self.navigation.clone())
            .child(content);
        if breadcrumb.len() > 1 {
            layout = layout.breadcrumb(breadcrumb);
        }
        if let (Some(tools), Some(viewer)) = (&self.shared.tools, context.viewer()) {
            layout = layout.topbar_end(tools(viewer));
        }
        HtmlDiv::new()
            .class("kxed-fly")
            .child(context.render(layout))
            .to_html()
    }

    fn schema_state(&self) -> Value {
        self.inner
            .as_ref()
            .map_or(Value::Null, |inner| inner.schema_state())
    }

    fn styles(&self) -> Vec<Style> {
        let mut styles = vec![crate::ADMIN_STYLE];
        if let Some(inner) = &self.inner {
            styles.extend(inner.styles());
        }
        styles
    }

    fn scripts(&self) -> Vec<Script> {
        self.inner
            .as_ref()
            .map_or_else(Vec::new, |inner| inner.scripts())
    }

    fn drop_component<'a>(&'a mut self) -> ComponentFuture<'a> {
        Box::pin(self.clear())
    }
}
