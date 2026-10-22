use crate::runtime::TopicMessage;
use crate::store::rendered::RenderedCollections;
use crate::store::FieldView;
use crate::{Assets, Dispatch, Effect, Html, RenderCtx, Script, Style};
use serde_json::Value;
use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

mod boxed;
mod chrome;
mod error;
mod language;
mod mount;
mod stream;
#[cfg(test)]
mod tests;
mod viewer;
pub use boxed::ComponentBox;
pub use chrome::PageChrome;
pub use error::{LiveError, LiveErrorKind, LiveResult, LiveResultExt};
pub(crate) use mount::AsyncLoad;
pub use mount::{MountCtx, MountReason};
pub use viewer::{TopicAuthorizer, Viewer, ViewerProfile, ViewerTenant};

pub type ComponentFuture<'a, T = LiveResult> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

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

pub struct EventCtx<'a> {
    viewer: &'a Viewer,
    effects: Vec<Effect>,
    assets: Assets,
    retained_assets: Assets,
    errors: BTreeMap<String, Vec<String>>,
    notifications: Vec<NotificationDraft>,
    dispatches: Vec<Dispatch>,
    return_value: Option<Value>,
    navigation: Option<DeferredNavigation>,
    render_page: bool,
    fields: Option<(Arc<Value>, Arc<RenderedCollections>)>,
    field_writes: Vec<(String, Value)>,
    language: crate::Language,
}

static NO_FIELD_STORE: Value = Value::Null;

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
    /// 权威整页渲染也不撤销的 effect（列表差量）所需的资产。
    pub retained_assets: Assets,
    pub validation_errors: BTreeMap<String, Vec<String>>,
    pub notifications: Vec<NotificationDraft>,
    pub dispatches: Vec<Dispatch>,
    pub navigation: Option<DeferredNavigation>,
    pub render_page: bool,
}

pub struct QueryCtx<'a> {
    viewer: &'a Viewer,
    return_value: Option<Value>,
    language: crate::Language,
}

impl<'a> QueryCtx<'a> {
    pub(crate) fn new(viewer: &'a Viewer, language: crate::Language) -> Self {
        Self {
            viewer,
            return_value: None,
            language,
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

impl<'a> EventCtx<'a> {
    pub(crate) fn new(viewer: &'a Viewer) -> Self {
        Self {
            viewer,
            effects: Vec::new(),
            assets: Assets::default(),
            retained_assets: Assets::default(),
            errors: BTreeMap::new(),
            notifications: Vec::new(),
            dispatches: Vec::new(),
            return_value: None,
            navigation: None,
            render_page: true,
            fields: None,
            field_writes: Vec::new(),
            language: crate::Language::default(),
        }
    }

    pub fn viewer(&self) -> &Viewer {
        self.viewer
    }

    /// 本次操作落地后的 field store，与组件 `schema_state` 经 `merge_schema` 合并即是
    /// runtime 下一次渲染看到的视图。组件据此取值才能看到 runtime 消费掉的 `$field.*` 调用。
    pub fn field_store(&self) -> &Value {
        self.fields().field_store()
    }

    /// 页面此刻展示的字段取值来源：`field_store` 加最近一次渲染登记的集合。
    /// 表单提交面经 `FieldView::merge` 取值，按声明值展示、用户没动过的集合也在其中。
    pub fn fields(&self) -> FieldView<'_> {
        match &self.fields {
            Some((store, collections)) => FieldView::new(store, collections),
            None => FieldView::from_store(&NO_FIELD_STORE),
        }
    }

    pub(crate) fn set_fields(&mut self, fields: Option<(Arc<Value>, Arc<RenderedCollections>)>) {
        self.fields = fields;
    }

    /// 把组件在应用时求出的值写回 field store 的 `path`（不带 `field:` 前缀），例如意图解析成的具体取值。
    /// 本条事件成功返回后按 `field:` 更新的规则落地并计入 store 预算，同一消息里的后续操作与快照都看到它。
    pub fn write_field(&mut self, path: impl Into<String>, value: Value) {
        self.field_writes.push((path.into(), value));
    }

    pub(crate) fn take_field_writes(&mut self) -> Vec<(String, Value)> {
        std::mem::take(&mut self.field_writes)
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

    pub fn add_error(&mut self, field: impl Into<String>, message: impl Into<String>) {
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
            retained_assets: self.retained_assets,
            validation_errors,
            notifications: self.notifications,
            dispatches: self.dispatches,
            navigation: self.navigation,
            render_page: self.render_page,
        }
    }
}

/// 页面组件。异步方法写成 `async fn`，runtime 把组件装进 [`ComponentBox`] 持有。
pub trait LiveComponent: Send + 'static {
    fn mount(&mut self, _ctx: &mut MountCtx<'_>) -> impl Future<Output = LiveResult> + Send {
        async { Ok(()) }
    }

    /// `<title>` 的内容。返回 `None` 时首屏回落到请求路径。
    /// 同步取值：mount 之后才被读一次，异步取数请在 `mount` 里做完再存进组件。
    fn title(&self) -> Option<String> {
        None
    }

    /// 页头主标题。与 `title` 分开是因为浏览器标签要带站点后缀，页头不带。
    fn heading(&self) -> Option<String> {
        None
    }

    fn subheading(&self) -> Option<String> {
        None
    }

    /// 只渲染的页面不必实现；浏览器发来的事件按未知 target 拒绝。
    fn event(
        &mut self,
        event: ComponentEvent,
        _ctx: &mut EventCtx<'_>,
    ) -> impl Future<Output = LiveResult> + Send {
        async move {
            Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            )))
        }
    }

    /// 接收 `LivecellRuntime::publish` 发到本页订阅 topic 的消息，在页锁内按本页 viewer 执行，返回后整页重渲染。
    /// 不实现它的页面收到消息时什么也不做；返回 `LiveError::forbidden` 时本页被摘除。
    fn info(
        &mut self,
        _message: &TopicMessage,
        ctx: &mut EventCtx<'_>,
    ) -> impl Future<Output = LiveResult> + Send {
        ctx.skip_render();
        async { Ok(()) }
    }

    /// 授权先于 query 的调用，避免创建查询 future 时就触发未授权的 service 操作。
    /// 拒绝时返回 `LiveError::forbidden`。
    fn authorize_query(&mut self, _viewer: &Viewer) -> impl Future<Output = LiveResult> + Send {
        async { Ok(()) }
    }

    fn query<'a>(
        &'a self,
        _event: ComponentEvent,
        _ctx: &'a mut QueryCtx<'_>,
    ) -> impl Future<Output = LiveResult> + Send {
        async { Err(LiveError::not_found("query is not supported")) }
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html;

    fn schema_state(&self) -> Value {
        Value::Null
    }

    fn styles(&self) -> Vec<Style> {
        Vec::new()
    }

    fn scripts(&self) -> Vec<Script> {
        Vec::new()
    }

    fn drop_component(&mut self) -> impl Future<Output = LiveResult> + Send {
        async { Ok(()) }
    }
}
