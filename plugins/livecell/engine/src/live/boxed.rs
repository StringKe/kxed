use super::{
    ComponentEvent, ComponentFuture, EventContext, LiveComponent, MountContext, QueryContext,
    TopicMessage, Viewer,
};
use crate::{Html, RenderContext, Script, Style};
use serde_json::Value;

/// 返回 `impl Future` 的 trait 不能做成 trait object，runtime 与组合页面经这一层装箱持有组件。
trait ErasedLiveComponent: Send + 'static {
    fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> ComponentFuture<'a>;
    fn title(&self) -> Option<String>;
    fn heading(&self) -> Option<String>;
    fn subheading(&self) -> Option<String>;
    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a>;
    fn info<'a>(
        &'a mut self,
        message: &'a TopicMessage,
        context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a>;
    fn authorize_query<'a>(&'a mut self, viewer: &'a Viewer) -> ComponentFuture<'a>;
    fn query<'a>(
        &'a self,
        event: ComponentEvent,
        context: &'a mut QueryContext<'_>,
    ) -> ComponentFuture<'a>;
    fn render(&self, context: RenderContext<'_>) -> Html;
    fn schema_state(&self) -> Value;
    fn styles(&self) -> Vec<Style>;
    fn scripts(&self) -> Vec<Script>;
    fn drop_component(&mut self) -> ComponentFuture<'_>;
}

impl<C: LiveComponent> ErasedLiveComponent for C {
    fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        Box::pin(LiveComponent::mount(self, context))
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

    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(LiveComponent::event(self, event, context))
    }

    fn info<'a>(
        &'a mut self,
        message: &'a TopicMessage,
        context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(LiveComponent::info(self, message, context))
    }

    fn authorize_query<'a>(&'a mut self, viewer: &'a Viewer) -> ComponentFuture<'a> {
        Box::pin(LiveComponent::authorize_query(self, viewer))
    }

    fn query<'a>(
        &'a self,
        event: ComponentEvent,
        context: &'a mut QueryContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(LiveComponent::query(self, event, context))
    }

    fn render(&self, context: RenderContext<'_>) -> Html {
        LiveComponent::render(self, context)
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

/// 装箱后的页面组件。runtime 的页面表与组合页面（例如 Fly 的 Panel 与关系页）持有它，
/// 方法与 [`LiveComponent`] 一一对应。
pub struct ComponentBox(Box<dyn ErasedLiveComponent>);

impl ComponentBox {
    pub fn new(component: impl LiveComponent) -> Self {
        Self(Box::new(component))
    }

    pub fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        ErasedLiveComponent::mount(&mut *self.0, context)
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

    pub fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        ErasedLiveComponent::event(&mut *self.0, event, context)
    }

    pub fn info<'a>(
        &'a mut self,
        message: &'a TopicMessage,
        context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        ErasedLiveComponent::info(&mut *self.0, message, context)
    }

    pub fn authorize_query<'a>(&'a mut self, viewer: &'a Viewer) -> ComponentFuture<'a> {
        ErasedLiveComponent::authorize_query(&mut *self.0, viewer)
    }

    /// 返回已装箱的 future：组件只要求 `Send`，借用它的 future 由组件自己保证可跨线程。
    pub fn query<'a>(
        &'a self,
        event: ComponentEvent,
        context: &'a mut QueryContext<'_>,
    ) -> ComponentFuture<'a> {
        ErasedLiveComponent::query(&*self.0, event, context)
    }

    pub fn render(&self, context: RenderContext<'_>) -> Html {
        ErasedLiveComponent::render(&*self.0, context)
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
