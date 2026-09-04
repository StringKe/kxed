use crate::{Assets, Dispatch, Effect, Html, RenderContext, Script, Style};
use serde_json::Value;
use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

mod mount;
pub use mount::{MountContext, MountReason};

pub type ComponentFuture<'a, T = Result<(), String>> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Viewer {
    subject: Option<Arc<str>>,
    tenant: Option<Arc<str>>,
}

/// topic 订阅鉴权回调：给定 viewer 与目标 topic，判断是否放行。
type TopicAuthorizerFn = Arc<dyn Fn(&Viewer, &str) -> bool + Send + Sync>;

#[derive(Clone)]
pub struct TopicAuthorizer(TopicAuthorizerFn);

impl TopicAuthorizer {
    pub fn new(authorize: impl Fn(&Viewer, &str) -> bool + Send + Sync + 'static) -> Self {
        Self(Arc::new(authorize))
    }

    pub fn authorize(&self, viewer: &Viewer, topic: &str) -> bool {
        (self.0)(viewer, topic)
    }
}

impl Default for TopicAuthorizer {
    fn default() -> Self {
        Self::new(|viewer, topic| !topic.starts_with("private:") || viewer.is_authenticated())
    }
}

impl Viewer {
    pub fn anonymous() -> Self {
        Self::default()
    }

    pub fn authenticated(subject: impl Into<Arc<str>>) -> Self {
        Self {
            subject: Some(subject.into()),
            tenant: None,
        }
    }

    pub fn with_tenant(mut self, tenant: impl Into<Arc<str>>) -> Self {
        self.tenant = Some(tenant.into());
        self
    }

    pub fn subject(&self) -> Option<&str> {
        self.subject.as_deref()
    }

    pub fn tenant(&self) -> Option<&str> {
        self.tenant.as_deref()
    }

    pub fn is_authenticated(&self) -> bool {
        self.subject.is_some()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ComponentEvent {
    pub target: String,
    pub payload: Value,
    pub operation: ComponentOperation,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ComponentOperation {
    Update { value: Value },
    Call { params: Vec<Value>, metadata: Value },
}

pub struct EventContext<'a> {
    viewer: &'a Viewer,
    effects: Vec<Effect>,
    assets: Assets,
    errors: BTreeMap<String, Vec<String>>,
    notifications: Vec<NotificationDraft>,
    dispatches: Vec<Dispatch>,
    return_value: Option<Value>,
    navigation: Option<DeferredNavigation>,
    render_page: bool,
}

pub(crate) struct DeferredNavigation {
    pub url: String,
}

#[derive(Clone)]
pub(crate) struct NotificationDraft {
    pub level: String,
    pub message: String,
}

pub(crate) struct EventOutput {
    pub effects: Vec<Effect>,
    pub assets: Assets,
    pub validation_errors: BTreeMap<String, Vec<String>>,
    pub notifications: Vec<NotificationDraft>,
    pub dispatches: Vec<Dispatch>,
    pub navigation: Option<DeferredNavigation>,
    pub render_page: bool,
}

pub struct QueryContext<'a> {
    viewer: &'a Viewer,
    return_value: Option<Value>,
}

impl<'a> QueryContext<'a> {
    pub(crate) fn new(viewer: &'a Viewer) -> Self {
        Self {
            viewer,
            return_value: None,
        }
    }

    pub fn viewer(&self) -> &Viewer {
        self.viewer
    }

    pub fn return_value(&mut self, value: impl Into<Value>) {
        self.return_value = Some(value.into());
    }

    pub(crate) fn take_return_value(&mut self) -> Option<Value> {
        self.return_value.take()
    }
}

impl<'a> EventContext<'a> {
    pub(crate) fn new(viewer: &'a Viewer) -> Self {
        Self {
            viewer,
            effects: Vec::new(),
            assets: Assets::default(),
            errors: BTreeMap::new(),
            notifications: Vec::new(),
            dispatches: Vec::new(),
            return_value: None,
            navigation: None,
            render_page: true,
        }
    }

    pub fn viewer(&self) -> &Viewer {
        self.viewer
    }

    pub fn effect(&mut self, effect: Effect) {
        match effect {
            Effect::Navigate { url } => self.navigate(url),
            // Remount 是框架控制信号：业务伪造它等于构造一个无凭据的换页写入端点，
            // 在事件管线入口静默丢弃，push/broadcast 路径另行返回错误。
            Effect::Remount { .. } => {}
            effect => self.effects.push(effect),
        }
    }

    pub fn morph(&mut self, target: impl Into<String>, html: Html) {
        self.assets.extend(html.assets());
        self.effects.push(Effect::Morph {
            target: target.into(),
            html: html.into_string(),
        });
    }

    pub fn patch(&mut self, target: impl Into<String>, html: Html) {
        self.morph(target, html);
        self.render_page = false;
    }

    pub fn skip_render(&mut self) {
        self.render_page = false;
    }

    pub fn render_page(&mut self) {
        self.render_page = true;
    }

    pub fn return_value(&mut self, value: impl Into<Value>) {
        self.return_value = Some(value.into());
    }

    pub fn dispatch(&mut self, name: impl Into<String>, params: impl IntoIterator<Item = Value>) {
        self.dispatches.push(Dispatch {
            name: name.into(),
            params: params.into_iter().collect(),
            self_only: false,
        });
    }

    pub fn dispatch_self(
        &mut self,
        name: impl Into<String>,
        params: impl IntoIterator<Item = Value>,
    ) {
        self.dispatches.push(Dispatch {
            name: name.into(),
            params: params.into_iter().collect(),
            self_only: true,
        });
    }

    pub(crate) fn take_return_value(&mut self) -> Option<Value> {
        self.return_value.take()
    }

    pub fn notify(&mut self, level: impl Into<String>, message: impl Into<String>) {
        self.notifications.push(NotificationDraft {
            level: level.into(),
            message: message.into(),
        });
    }

    pub fn redirect(&mut self, url: impl Into<String>) {
        self.effect(Effect::Redirect { url: url.into() });
    }

    pub fn navigate(&mut self, url: impl Into<String>) {
        self.navigation = Some(DeferredNavigation { url: url.into() });
    }

    pub fn invalidate(&mut self, field: impl Into<String>, message: impl Into<String>) {
        self.errors
            .entry(field.into())
            .or_default()
            .push(message.into());
    }

    pub fn is_valid(&self) -> bool {
        self.errors.is_empty()
    }

    pub(crate) fn into_output(mut self) -> EventOutput {
        let validation_errors = self.errors;
        if !validation_errors.is_empty() {
            self.effects.push(Effect::Validation {
                errors: serde_json::to_value(&validation_errors)
                    .expect("validation errors always serialize"),
            });
        }
        EventOutput {
            effects: self.effects,
            assets: self.assets,
            validation_errors,
            notifications: self.notifications,
            dispatches: self.dispatches,
            navigation: self.navigation,
            render_page: self.render_page,
        }
    }
}

pub trait LiveComponent: Send + 'static {
    fn mount<'a>(&'a mut self, _context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a>;

    fn query<'a>(
        &'a self,
        _event: ComponentEvent,
        _context: &'a mut QueryContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async { Err("query is not supported".to_string()) })
    }

    fn render(&self, context: RenderContext<'_>) -> Html;

    fn schema_state(&self) -> Value {
        Value::Null
    }

    fn styles(&self) -> Vec<Style> {
        Vec::new()
    }

    fn scripts(&self) -> Vec<Script> {
        Vec::new()
    }

    fn drop_component<'a>(&'a mut self) -> ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }
}
