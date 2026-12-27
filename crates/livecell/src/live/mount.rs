use super::{Viewer, ViewerProfile};
use serde::Serialize;
use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

/// `MountCtx::load_async` 登记的一个后台加载：结果在 future 里就序列化好，runtime 只搬运 JSON。
pub(crate) struct AsyncLoad {
    pub(crate) key: String,
    pub(crate) future: Pin<Box<dyn Future<Output = serde_json::Result<serde_json::Value>> + Send>>,
}

/// 本次 mount 的触发来源。业务据此在 Remount 时抑制 mount() 的一次性副作用（写草稿行、占号、审计），因为重挂不等于业务首次初始化。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum MountReason {
    Initial,
    Navigate,
    Remount,
}

pub struct MountCtx<'a> {
    path: String,
    route_pattern: Arc<str>,
    params: BTreeMap<String, String>,
    query: Option<String>,
    viewer: &'a Viewer,
    topics: Vec<String>,
    loads: Vec<AsyncLoad>,
    reason: MountReason,
    language: crate::Language,
    profile: ViewerProfile,
    runner: Option<Arc<dyn super::ProcedureRunner>>,
    #[cfg(feature = "fly")]
    recovery: Option<crate::runtime::recovery::MountRecovery>,
}

impl<'a> MountCtx<'a> {
    pub(crate) fn new(
        path: &str,
        route_pattern: Arc<str>,
        params: BTreeMap<String, String>,
        query: Option<&str>,
        viewer: &'a Viewer,
        reason: MountReason,
    ) -> Self {
        Self {
            path: path.to_string(),
            route_pattern,
            params,
            query: query.map(str::to_string),
            viewer,
            topics: Vec::new(),
            loads: Vec::new(),
            reason,
            language: crate::Language::default(),
            profile: ViewerProfile::default(),
            runner: None,
            #[cfg(feature = "fly")]
            recovery: None,
        }
    }

    #[cfg(feature = "fly")]
    pub(crate) fn with_recovery(
        mut self,
        recovery: crate::runtime::recovery::MountRecovery,
    ) -> Self {
        self.recovery = Some(recovery);
        self
    }

    #[cfg(feature = "fly")]
    pub(crate) fn recovery_mut(&mut self) -> Option<&mut crate::runtime::recovery::MountRecovery> {
        self.recovery.as_mut()
    }

    pub(crate) fn with_language(mut self, language: crate::Language) -> Self {
        self.language = language;
        self
    }

    pub(crate) fn with_runner(mut self, runner: Option<Arc<dyn super::ProcedureRunner>>) -> Self {
        self.runner = runner;
        self
    }

    /// 以本页 viewer 调用 procedure；宿主没有装入 runner 时是 `Unavailable`。
    pub fn procedures(&self) -> crate::LiveResult<super::Procedures<'_>> {
        super::procedure::procedures(self.runner.as_ref(), self.viewer)
    }

    pub fn reason(&self) -> MountReason {
        self.reason
    }

    /// 本 page 的语言，取数阶段需要按语言准备数据时读它。
    pub fn locale(&self) -> &crate::Locale {
        self.language.locale()
    }

    /// 应用装进 runtime 的目录。mount 期取文案直接把 `ctx` 当作 `PageLanguage` 传。
    pub fn catalog(&self) -> Option<&crate::Catalog> {
        self.language.catalog()
    }

    /// 本 page 的 locale 与应用目录，供要在 `title`、`heading` 这类同步方法里取文案的组件存下。
    pub fn language(&self) -> crate::Language {
        self.language.clone()
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn route_pattern(&self) -> &str {
        &self.route_pattern
    }

    pub fn param(&self, name: &str) -> Option<&str> {
        self.params.get(name).map(String::as_str)
    }

    pub fn params(&self) -> &BTreeMap<String, String> {
        &self.params
    }

    pub fn query(&self) -> Option<&str> {
        self.query.as_deref()
    }

    pub fn viewer(&self) -> &Viewer {
        self.viewer
    }

    /// 外层宿主组件（Fly 的 Panel）取到的展示资料；没有宿主提供时为空资料。
    pub fn viewer_profile(&self) -> &ViewerProfile {
        &self.profile
    }

    /// 宿主组件在 mount 内层组件之前写入；render 时经 `RenderCtx::with_viewer_profile` 交给同一份。
    pub fn set_viewer_profile(&mut self, profile: ViewerProfile) {
        self.profile = profile;
    }

    pub fn subscribe(&mut self, topic: impl Into<String>) {
        let topic = topic.into();
        if !self.topics.contains(&topic) {
            self.topics.push(topic);
        }
    }

    /// 到目前为止本页登记的 topic，按首次登记的先后排列。外层组件据此区分哪些 topic 属于内层组件。
    #[cfg(feature = "fly")]
    pub(crate) fn subscribed_topics(&self) -> &[String] {
        &self.topics
    }

    /// 首屏不等这个 future：页面登记成功后它在后台执行，完成时结果以 `name` 等于 `key`、`topic` 为空串的 `TopicMessage` 交给本页 `info`，在页锁内执行并按 `info` 的结论重渲染。
    /// future 里读到的面板默认值、查看者时区与 `current_procedures()` 与登记时一致。
    /// 同一个 key 只采用最后一次登记；页面卸载时尚未完成的 future 被取消；`MountReason::Remount` 下不登记，future 直接丢弃。
    pub fn load_async<T: Serialize>(
        &mut self,
        key: impl Into<String>,
        future: impl Future<Output = T> + Send + 'static,
    ) {
        if self.reason == MountReason::Remount {
            return;
        }
        let key = key.into();
        self.loads.retain(|load| load.key != key);
        let future = super::carried::Carried::capture().run(super::procedure::carry(future));
        let future = Box::pin(async move { serde_json::to_value(future.await) });
        self.loads.push(AsyncLoad { key, future });
    }

    pub(crate) fn into_parts(self) -> (Vec<String>, Vec<AsyncLoad>) {
        (self.topics, self.loads)
    }
}

impl crate::i18n::PageLanguage for MountCtx<'_> {
    fn locale(&self) -> &crate::Locale {
        MountCtx::locale(self)
    }

    fn catalog(&self) -> Option<&crate::Catalog> {
        MountCtx::catalog(self)
    }
}
