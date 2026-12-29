use crate::runtime::TopicMessage;
use crate::store::{FieldView, rendered::RenderedCollections};
use crate::{
    AssetCollector, Assets, Dispatch, Effect, HtmlBuffer, JsonPatchFrame, RenderSink, RenderSsr,
};
use serde_json::Value;
use std::{collections::BTreeMap, future::Future, pin::Pin, sync::Arc};

mod append;
mod boxed;
mod carried;
mod chrome;
mod component;
mod denied;
mod error;
mod language;
mod mount;
mod procedure;
mod query;
mod stream;
mod streams;
#[cfg(test)]
mod tests;
mod viewer;
pub use boxed::ComponentBox;
pub use chrome::PageChrome;
pub use component::LiveComponent;
pub use denied::{DeniedSubmit, SubmitRejection, SubmitRejectionHook, SubmitRejectionKind};
#[cfg(feature = "sdui")]
pub(crate) use error::UNAVAILABLE_MESSAGE;
pub use error::{FieldErrors, LiveError, LiveErrorKind, LiveResult, LiveResultExt};
pub(crate) use mount::AsyncLoad;
pub use mount::{MountCtx, MountReason};
pub(crate) use procedure::within;
pub use procedure::{
    OwnedProcedures, ProcedureInfo, ProcedureKind, ProcedureRunner, Procedures, ResourceMutation,
    current_procedures,
};
pub use query::QueryCtx;
pub(crate) use streams::StreamSource;
pub use streams::{LiveStream, StreamItem, StreamSpec};
#[cfg(feature = "fly")]
pub(crate) use viewer::ViewerSession;
pub use viewer::{Viewer, ViewerProfile, ViewerTenant};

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
    view_assets: AssetCollector,
    retained_view_assets: AssetCollector,
    frames: Option<crate::runtime::FrameSink>,
    /// 没能单独送出的 `append_html` 片段，按 target 合并后随回执送达。
    appended: Vec<(String, String)>,
    errors: BTreeMap<String, Vec<String>>,
    notifications: Vec<NotificationDraft>,
    dispatches: Vec<Dispatch>,
    return_value: Option<Value>,
    navigation: Option<DeferredNavigation>,
    render_page: bool,
    fields: Option<(Arc<Value>, Arc<RenderedCollections>)>,
    previous_field: Option<(String, Option<Value>)>,
    field_writes: Vec<(String, Value)>,
    #[cfg(feature = "fly")]
    discard_form_values: Option<std::collections::BTreeSet<String>>,
    language: crate::Language,
    runner: Option<Arc<dyn ProcedureRunner>>,
    streams: Vec<StreamSpec>,
    publishes: Vec<TopicMessage>,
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
    /// 权威整页渲染也不撤销的 effect（列表差量与追加片段）所需的资产。
    pub retained_assets: Assets,
    pub view_assets: kxed_view::Assets,
    pub retained_view_assets: kxed_view::Assets,
    /// 随回执送达的追加片段，排在 page region morph 之前。
    pub appended: Vec<Effect>,
    pub validation_errors: BTreeMap<String, Vec<String>>,
    pub notifications: Vec<NotificationDraft>,
    pub dispatches: Vec<Dispatch>,
    pub navigation: Option<DeferredNavigation>,
    pub render_page: bool,
    pub streams: Vec<StreamSpec>,
}

impl<'a> EventCtx<'a> {
    pub(crate) fn new(viewer: &'a Viewer) -> Self {
        Self {
            viewer,
            effects: Vec::new(),
            assets: Assets::default(),
            retained_assets: Assets::default(),
            view_assets: AssetCollector::new(),
            retained_view_assets: AssetCollector::new(),
            frames: None,
            appended: Vec::new(),
            errors: BTreeMap::new(),
            notifications: Vec::new(),
            dispatches: Vec::new(),
            return_value: None,
            navigation: None,
            render_page: true,
            fields: None,
            previous_field: None,
            field_writes: Vec::new(),
            #[cfg(feature = "fly")]
            discard_form_values: None,
            language: crate::Language::default(),
            runner: None,
            streams: Vec::new(),
            publishes: Vec::new(),
        }
    }

    pub(crate) fn with_runner(mut self, runner: Option<Arc<dyn ProcedureRunner>>) -> Self {
        self.runner = runner;
        self
    }

    pub fn viewer(&self) -> &Viewer {
        self.viewer
    }

    /// 以本页 viewer 调用 procedure；宿主没有装入 runner 时是 `Unavailable`。
    pub fn procedures(&self) -> LiveResult<Procedures<'_>> {
        procedure::procedures(self.runner.as_ref(), self.viewer)
    }

    /// 本次操作落地后的 field store，与组件 `schema_state` 经 `merge_schema` 合并即是 runtime 下一次渲染看到的视图。组件据此取值才能看到 runtime 消费掉的 `$field.*` 调用。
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

    pub(crate) fn set_previous_field(&mut self, previous: Option<(String, Option<Value>)>) {
        self.previous_field = previous;
    }

    /// runtime 在本次字段写入落地前采样的旧展示值；外层 `None` 表示当前并非由 runtime 采样该路径。
    pub fn previous_field_value(&self, path: &str) -> Option<Option<&Value>> {
        let (recorded, value) = self.previous_field.as_ref()?;
        (recorded == path).then_some(value.as_ref())
    }

    /// 把组件在应用时求出的值写回 field store 的 `path`（不带 `field:` 前缀），例如意图解析成的具体取值。
    /// 本条事件成功返回后按 `field:` 更新的规则落地并计入 store 预算，同一消息里的后续操作与快照都看到它。
    pub fn write_field(&mut self, path: impl Into<String>, value: Value) {
        self.field_writes.push((path.into(), value));
    }

    pub(crate) fn take_field_writes(&mut self) -> Vec<(String, Value)> {
        std::mem::take(&mut self.field_writes)
    }

    #[cfg(feature = "fly")]
    pub(crate) fn discard_form_values(&mut self, preserve: std::collections::BTreeSet<String>) {
        self.discard_form_values = Some(preserve);
    }

    #[cfg(feature = "fly")]
    pub(crate) fn take_discard_form_values(
        &mut self,
    ) -> Option<std::collections::BTreeSet<String>> {
        self.discard_form_values.take()
    }

    #[cfg(feature = "fly")]
    pub(crate) fn is_rendered_cursor(&self, path: &str) -> bool {
        matches!(
            self.fields
                .as_ref()
                .and_then(|(_, collections)| collections.get(path)),
            Some(crate::store::rendered::RenderedCollection::Cursor { .. })
        )
    }

    pub fn effect(&mut self, effect: Effect) {
        match effect {
            Effect::Navigate { url } => self.navigate(url),
            // Remount 是框架控制信号：业务伪造它等于构造一个无凭据的换页写入端点，在事件管线入口静默丢弃，push/broadcast 路径另行返回错误。
            Effect::Remount { .. } => {}
            effect => self.effects.push(effect),
        }
    }

    pub fn morph(&mut self, target: impl Into<String>, view: impl RenderSsr) {
        let mut buf = HtmlBuffer::new();
        let mut sink = RenderSink::new(&mut buf, &mut self.view_assets);
        view.render_to(&mut sink);
        self.effects.push(Effect::Morph {
            target: target.into(),
            html: buf.into_string(),
        });
    }

    pub fn patch(&mut self, target: impl Into<String>, view: impl RenderSsr) {
        self.morph(target, view);
        self.render_page = false;
    }

    pub fn patch_frame(&mut self, target: impl Into<String>, frame: JsonPatchFrame) {
        self.effects.push(Effect::Patch {
            target: target.into(),
            frame,
        });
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
    #[cfg(feature = "sdui")]
    pub(crate) fn push_url(&mut self, url: impl Into<String>) {
        self.effects.push(Effect::Navigate { url: url.into() });
    }
    #[cfg(feature = "fly")]
    pub(crate) fn pending_navigation_url(&self) -> Option<&str> {
        self.navigation.as_ref().map(|nav| nav.url.as_str())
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

    /// 返回本次事件已登记校验错误的字段名列表（按字典序去重）。
    pub fn error_fields(&self) -> Vec<String> {
        self.errors.keys().cloned().collect()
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
            view_assets: self.view_assets.finish(),
            retained_view_assets: self.retained_view_assets.finish(),
            appended: self
                .appended
                .into_iter()
                .map(|(target, html)| Effect::Append { target, html })
                .collect(),
            validation_errors,
            notifications: self.notifications,
            dispatches: self.dispatches,
            navigation: self.navigation,
            render_page: self.render_page,
            streams: self.streams,
        }
    }
}
