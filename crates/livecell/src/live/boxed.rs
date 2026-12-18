use super::{
    ComponentEvent, ComponentFuture, EventCtx, LiveComponent, MountCtx, QueryCtx, StreamItem,
    StreamSpec, TopicMessage, Viewer,
};
use crate::{BlockSnapshot, HeadTag, RenderCtx, RenderSink, RenderSsr, Script, Style};
use serde_json::Value;

/// 返回 `impl Future` 的 trait 不能做成 trait object，runtime 与组合页面经这一层装箱持有组件。
trait ErasedLiveComponent: Send + 'static {
    fn component_name(&self) -> &'static str;
    fn mount<'a>(&'a mut self, ctx: &'a mut MountCtx<'_>) -> ComponentFuture<'a>;
    fn title(&self) -> Option<String>;
    fn heading(&self) -> Option<String>;
    fn subheading(&self) -> Option<String>;
    fn parent_label(&self) -> Option<String>;
    fn breadcrumb_label(&self) -> Option<String>;
    fn status(&self) -> Option<u16>;
    fn head(&self) -> Vec<HeadTag>;
    fn push_transport(&self) -> Option<crate::PushTransport>;
    fn should_clear_on_forbidden_event(&self) -> bool;
    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        ctx: &'a mut EventCtx<'_>,
    ) -> ComponentFuture<'a>;
    fn info<'a>(
        &'a mut self,
        message: &'a TopicMessage,
        ctx: &'a mut EventCtx<'_>,
    ) -> ComponentFuture<'a>;
    fn streams(&self) -> Vec<StreamSpec>;
    fn on_stream<'a>(
        &'a mut self,
        item: StreamItem,
        ctx: &'a mut EventCtx<'_>,
    ) -> ComponentFuture<'a>;
    fn authorize_query<'a>(&'a mut self, viewer: &'a Viewer) -> ComponentFuture<'a>;
    fn query<'a>(&'a self, event: ComponentEvent, ctx: &'a mut QueryCtx<'_>)
        -> ComponentFuture<'a>;
    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>);
    fn snapshot(&self, ctx: RenderCtx<'_>) -> Option<BlockSnapshot>;
    fn schema_state(&self) -> Value;
    fn styles(&self) -> Vec<Style>;
    fn scripts(&self) -> Vec<Script>;
    fn drop_component(&mut self) -> ComponentFuture<'_>;
}

impl<C: LiveComponent> ErasedLiveComponent for C {
    fn component_name(&self) -> &'static str {
        std::any::type_name::<C>()
    }

    fn mount<'a>(&'a mut self, ctx: &'a mut MountCtx<'_>) -> ComponentFuture<'a> {
        Box::pin(LiveComponent::mount(self, ctx))
    }

    fn title(&self) -> Option<String> {
        LiveComponent::title(self)
    }

    fn heading(&self) -> Option<String> {
        LiveComponent::heading(self)
    }

    fn subheading(&self) -> Option<String> {
        LiveComponent::subheading(self)
    }

    fn parent_label(&self) -> Option<String> {
        LiveComponent::parent_label(self)
    }

    fn breadcrumb_label(&self) -> Option<String> {
        LiveComponent::breadcrumb_label(self)
    }

    fn status(&self) -> Option<u16> {
        LiveComponent::status(self)
    }

    fn head(&self) -> Vec<HeadTag> {
        LiveComponent::head(self)
    }

    fn push_transport(&self) -> Option<crate::PushTransport> {
        LiveComponent::push_transport(self)
    }

    fn should_clear_on_forbidden_event(&self) -> bool {
        LiveComponent::should_clear_on_forbidden_event(self)
    }

    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        ctx: &'a mut EventCtx<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(LiveComponent::event(self, event, ctx))
    }

    fn info<'a>(
        &'a mut self,
        message: &'a TopicMessage,
        ctx: &'a mut EventCtx<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(LiveComponent::info(self, message, ctx))
    }

    fn streams(&self) -> Vec<StreamSpec> {
        LiveComponent::streams(self)
    }

    fn on_stream<'a>(
        &'a mut self,
        item: StreamItem,
        ctx: &'a mut EventCtx<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(LiveComponent::on_stream(self, item, ctx))
    }

    fn authorize_query<'a>(&'a mut self, viewer: &'a Viewer) -> ComponentFuture<'a> {
        Box::pin(LiveComponent::authorize_query(self, viewer))
    }

    fn query<'a>(
        &'a self,
        event: ComponentEvent,
        ctx: &'a mut QueryCtx<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(LiveComponent::query(self, event, ctx))
    }

    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        LiveComponent::render(self, ctx).render_to(sink)
    }

    fn snapshot(&self, ctx: RenderCtx<'_>) -> Option<BlockSnapshot> {
        LiveComponent::snapshot(self, ctx)
    }

    fn schema_state(&self) -> Value {
        LiveComponent::schema_state(self)
    }

    fn styles(&self) -> Vec<Style> {
        LiveComponent::styles(self)
    }

    fn scripts(&self) -> Vec<Script> {
        LiveComponent::scripts(self)
    }

    fn drop_component(&mut self) -> ComponentFuture<'_> {
        Box::pin(LiveComponent::drop_component(self))
    }
}

/// 装箱后的页面组件。runtime 的页面表与组合页面（例如 Fly 的 Panel 与关系页）持有它，方法与 [`LiveComponent`] 一一对应。
pub struct ComponentBox(Box<dyn ErasedLiveComponent>);

impl ComponentBox {
    pub fn new(component: impl LiveComponent) -> Self {
        Self(Box::new(component))
    }

    pub fn component_name(&self) -> &'static str {
        ErasedLiveComponent::component_name(&*self.0)
    }

    pub fn mount<'a>(&'a mut self, ctx: &'a mut MountCtx<'_>) -> ComponentFuture<'a> {
        ErasedLiveComponent::mount(&mut *self.0, ctx)
    }

    pub fn title(&self) -> Option<String> {
        ErasedLiveComponent::title(&*self.0)
    }

    pub fn heading(&self) -> Option<String> {
        ErasedLiveComponent::heading(&*self.0)
    }

    pub fn subheading(&self) -> Option<String> {
        ErasedLiveComponent::subheading(&*self.0)
    }

    pub fn parent_label(&self) -> Option<String> {
        ErasedLiveComponent::parent_label(&*self.0)
    }

    pub fn breadcrumb_label(&self) -> Option<String> {
        ErasedLiveComponent::breadcrumb_label(&*self.0)
    }

    pub fn status(&self) -> Option<u16> {
        ErasedLiveComponent::status(&*self.0)
    }

    pub fn head(&self) -> Vec<HeadTag> {
        ErasedLiveComponent::head(&*self.0)
    }

    pub fn push_transport(&self) -> Option<crate::PushTransport> {
        ErasedLiveComponent::push_transport(&*self.0)
    }

    pub fn should_clear_on_forbidden_event(&self) -> bool {
        ErasedLiveComponent::should_clear_on_forbidden_event(&*self.0)
    }

    pub fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        ctx: &'a mut EventCtx<'_>,
    ) -> ComponentFuture<'a> {
        ErasedLiveComponent::event(&mut *self.0, event, ctx)
    }

    pub fn info<'a>(
        &'a mut self,
        message: &'a TopicMessage,
        ctx: &'a mut EventCtx<'_>,
    ) -> ComponentFuture<'a> {
        ErasedLiveComponent::info(&mut *self.0, message, ctx)
    }

    pub fn streams(&self) -> Vec<StreamSpec> {
        ErasedLiveComponent::streams(&*self.0)
    }

    pub fn on_stream<'a>(
        &'a mut self,
        item: StreamItem,
        ctx: &'a mut EventCtx<'_>,
    ) -> ComponentFuture<'a> {
        ErasedLiveComponent::on_stream(&mut *self.0, item, ctx)
    }

    pub fn authorize_query<'a>(&'a mut self, viewer: &'a Viewer) -> ComponentFuture<'a> {
        ErasedLiveComponent::authorize_query(&mut *self.0, viewer)
    }

    /// 返回已装箱的 future：组件只要求 `Send`，借用它的 future 由组件自己保证可跨线程。
    pub fn query<'a>(
        &'a self,
        event: ComponentEvent,
        ctx: &'a mut QueryCtx<'_>,
    ) -> ComponentFuture<'a> {
        ErasedLiveComponent::query(&*self.0, event, ctx)
    }

    pub fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        ErasedLiveComponent::render(&*self.0, ctx, sink)
    }

    pub fn snapshot(&self, ctx: RenderCtx<'_>) -> Option<BlockSnapshot> {
        ErasedLiveComponent::snapshot(&*self.0, ctx)
    }

    pub fn schema_state(&self) -> Value {
        ErasedLiveComponent::schema_state(&*self.0)
    }

    pub fn styles(&self) -> Vec<Style> {
        ErasedLiveComponent::styles(&*self.0)
    }

    pub fn scripts(&self) -> Vec<Script> {
        ErasedLiveComponent::scripts(&*self.0)
    }

    pub fn drop_component(&mut self) -> ComponentFuture<'_> {
        ErasedLiveComponent::drop_component(&mut *self.0)
    }
}
