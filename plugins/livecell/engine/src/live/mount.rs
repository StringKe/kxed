use super::Viewer;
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

pub struct MountContext<'a> {
    path: String,
    route_pattern: Arc<str>,
    params: BTreeMap<String, String>,
    query: Option<String>,
    viewer: &'a Viewer,
    topics: Vec<String>,
    reason: MountReason,
    denied: bool,
    unavailable: bool,
}

impl<'a> MountContext<'a> {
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
            denied: false,
            unavailable: false,
        }
    }

    pub fn reason(&self) -> MountReason {
        self.reason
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

    /// 拒绝后不注册页面或订阅，host 可以据此返回 403。
    pub fn deny_access(&mut self) {
        self.denied = true;
    }

    pub(crate) fn access_denied(&self) -> bool {
        self.denied
    }

    /// 标记之后 mount 返回的 Err 按依赖暂时不可用处理：host 回带 Retry-After 的 503，
    /// 浏览器按暂时故障重试，而不是当成组件缺陷。
    pub fn mark_unavailable(&mut self) {
        self.unavailable = true;
    }

    pub(crate) fn marked_unavailable(&self) -> bool {
        self.unavailable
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
