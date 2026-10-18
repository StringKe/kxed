use super::{Viewer, ViewerProfile};
use std::collections::BTreeMap;
use std::sync::Arc;

/// 本次 mount 的触发来源。业务据此在 Remount 时抑制 mount() 的一次性副作用
/// （写草稿行、占号、审计），因为重挂不等于业务首次初始化。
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
    reason: MountReason,
    locale: crate::Locale,
    catalog: Option<Arc<crate::Catalog>>,
    profile: ViewerProfile,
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
            reason,
            locale: crate::Locale::en(),
            catalog: None,
            profile: ViewerProfile::default(),
        }
    }

    pub(crate) fn with_locale(
        mut self,
        locale: crate::Locale,
        catalog: Option<Arc<crate::Catalog>>,
    ) -> Self {
        self.locale = locale;
        self.catalog = catalog;
        self
    }

    pub fn reason(&self) -> MountReason {
        self.reason
    }

    /// 本 page 的语言，取数阶段需要按语言准备数据时读它。
    pub fn locale(&self) -> &crate::Locale {
        &self.locale
    }

    /// 应用装进 runtime 的目录。mount 期取文案直接把 `ctx` 当作 `PageLanguage` 传。
    pub fn catalog(&self) -> Option<&crate::Catalog> {
        self.catalog.as_deref()
    }

    /// 本 page 的 locale 与应用目录，供要在 `title`、`heading` 这类同步方法里取文案的组件存下。
    pub fn language(&self) -> crate::Language {
        crate::Language::new(self.locale.clone(), self.catalog.clone())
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

    pub(crate) fn into_topics(self) -> Vec<String> {
        self.topics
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
