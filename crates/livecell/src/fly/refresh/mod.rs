//! Fly 统一自动刷新底座：以声明式 [`RefreshPolicy`] 描述 topic 订阅、合并窗口与条件轮询，
//! 由内部 [`RefreshDriver`] 与 [`is_user_interacting`] 在列表页、详情页、仪表盘、工作台与内嵌子表间复用。

#[cfg_attr(not(test), allow(dead_code))]
mod driver;
#[cfg_attr(not(test), allow(dead_code))]
mod interaction;
#[cfg(test)]
mod tests;

#[cfg_attr(not(test), allow(unused_imports))]
pub(crate) use driver::{RefreshDriver, RefreshTick};
#[cfg_attr(not(test), allow(unused_imports))]
pub(crate) use interaction::is_user_interacting;

use crate::Viewer;
use serde_json::Value;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

/// 同一页 topic 信号的默认合并窗口。
pub const DEFAULT_REFRESH_COALESCE: Duration = Duration::from_secs(1);
/// 合并窗口允许的最短时长，防止高频事件放大为每条一次查询。
pub const MIN_REFRESH_COALESCE: Duration = Duration::from_millis(100);
/// 定时轮询允许的最短间隔，防止误配成毫秒级热循环。
pub const MIN_REFRESH_INTERVAL: Duration = Duration::from_secs(1);

type TopicResolver = Arc<dyn Fn(&Viewer) -> Option<String> + Send + Sync>;
type RowsPredicate = Arc<dyn Fn(&[Value]) -> bool + Send + Sync>;
type RecordPredicate = Arc<dyn Fn(&Value) -> bool + Send + Sync>;

#[derive(Clone)]
enum TopicSource {
    Static(String),
    Dynamic(TopicResolver),
}

/// 页面或子块的自动刷新策略：支持静态/按 `Viewer` 派生的 topic 订阅、合并窗口与条件轮询。
#[derive(Clone)]
pub struct RefreshPolicy {
    topics: Vec<TopicSource>,
    coalesce: Duration,
    poll_interval: Option<Duration>,
    max_polls: Option<usize>,
    rows_predicate: Option<RowsPredicate>,
    record_predicate: Option<RecordPredicate>,
}

impl Default for RefreshPolicy {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for RefreshPolicy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let static_topics: Vec<&str> = self
            .topics
            .iter()
            .filter_map(|source| match source {
                TopicSource::Static(topic) => Some(topic.as_str()),
                TopicSource::Dynamic(_) => None,
            })
            .collect();
        let dynamic_topics = self.topics.len() - static_topics.len();
        f.debug_struct("RefreshPolicy")
            .field("static_topics", &static_topics)
            .field("dynamic_topics", &dynamic_topics)
            .field("coalesce", &self.coalesce)
            .field("poll_interval", &self.poll_interval)
            .field("max_polls", &self.max_polls)
            .field("has_rows_predicate", &self.rows_predicate.is_some())
            .field("has_record_predicate", &self.record_predicate.is_some())
            .finish()
    }
}

impl RefreshPolicy {
    /// 构造空白刷新策略，默认合并窗口为 [`DEFAULT_REFRESH_COALESCE`]。
    pub fn new() -> Self {
        Self {
            topics: Vec::new(),
            coalesce: DEFAULT_REFRESH_COALESCE,
            poll_interval: None,
            max_polls: None,
            rows_predicate: None,
            record_predicate: None,
        }
    }

    /// 按静态 topic 构造刷新策略，等价于 `RefreshPolicy::new().topic(topic)`。
    pub fn on_topic(topic: impl Into<String>) -> Self {
        Self::new().topic(topic)
    }

    /// 按 `Viewer` 派生 topic 构造刷新策略，等价于 `RefreshPolicy::new().topic_for(topic)`。
    pub fn on_topic_for(topic: impl Fn(&Viewer) -> Option<String> + Send + Sync + 'static) -> Self {
        Self::new().topic_for(topic)
    }

    /// 按固定间隔构造定时轮询策略，等价于 `RefreshPolicy::new().refresh_every(every)`。
    pub fn every(every: Duration) -> Self {
        Self::new().refresh_every(every)
    }

    /// 追加单个静态订阅 topic；空串会被忽略。
    pub fn topic(mut self, topic: impl Into<String>) -> Self {
        let topic = topic.into();
        if !topic.is_empty() {
            self.topics.push(TopicSource::Static(topic));
        }
        self
    }

    /// 追加按 `Viewer` 动态计算的订阅 topic；返回 `None` 或空串时该 viewer 不订阅。
    pub fn topic_for(
        mut self,
        topic: impl Fn(&Viewer) -> Option<String> + Send + Sync + 'static,
    ) -> Self {
        self.topics.push(TopicSource::Dynamic(Arc::new(topic)));
        self
    }

    /// 设定同一页 topic 信号的合并窗口，短于 [`MIN_REFRESH_COALESCE`] 时抬升至下限。
    pub fn coalesce_within(mut self, window: Duration) -> Self {
        self.coalesce = window.max(MIN_REFRESH_COALESCE);
        self
    }

    /// 设定定时轮询间隔，短于 [`MIN_REFRESH_INTERVAL`] 时抬升至下限。
    pub fn refresh_every(mut self, every: Duration) -> Self {
        self.poll_interval = Some(every.max(MIN_REFRESH_INTERVAL));
        self
    }

    /// 列表页条件轮询：按当前已加载记录数组决定是否保持轮询。
    pub fn while_rows(mut self, pred: impl Fn(&[Value]) -> bool + Send + Sync + 'static) -> Self {
        self.rows_predicate = Some(Arc::new(pred));
        self
    }

    /// 列表页快捷条件轮询：任一行满足条件即持续轮询，全部退出条件后自动停流。
    pub fn while_any_row(self, pred: impl Fn(&Value) -> bool + Send + Sync + 'static) -> Self {
        self.while_rows(move |rows| rows.iter().any(&pred))
    }

    /// 详情页条件轮询：按当前已加载单条记录决定是否保持轮询。
    pub fn while_record(mut self, pred: impl Fn(&Value) -> bool + Send + Sync + 'static) -> Self {
        self.record_predicate = Some(Arc::new(pred));
        self
    }

    /// 设定定时轮询最大次数护栏，达到后自动停流直到重置。
    pub fn max_polls(mut self, limit: usize) -> Self {
        self.max_polls = Some(limit);
        self
    }

    /// 仅供单元测试使用，绕过最小轮询间隔限制以支持毫秒级快测。
    #[cfg(test)]
    pub(crate) fn refresh_every_unchecked(mut self, every: Duration) -> Self {
        self.poll_interval = Some(every);
        self
    }

    /// 仅供单元测试使用，绕过最小合并窗口限制以支持毫秒级快测。
    #[cfg(test)]
    pub(crate) fn coalesce_within_unchecked(mut self, window: Duration) -> Self {
        self.coalesce = window;
        self
    }

    /// 按当前 `Viewer` 解析去重后的订阅 topic 列表，过滤空串并保留首次出现顺序。
    pub fn resolve_topics(&self, viewer: &Viewer) -> Vec<String> {
        let mut resolved = Vec::new();
        for source in &self.topics {
            let candidate = match source {
                TopicSource::Static(topic) => Some(topic.clone()),
                TopicSource::Dynamic(resolver) => resolver(viewer),
            };
            if let Some(topic) = candidate
                && !topic.is_empty()
                && !resolved.contains(&topic)
            {
                resolved.push(topic);
            }
        }
        resolved
    }

    /// 已配置的定时轮询间隔；未启用轮询时返回 `None`。
    pub fn poll_interval(&self) -> Option<Duration> {
        self.poll_interval
    }

    /// topic 信号的合并窗口时长。
    pub fn coalesce_window(&self) -> Duration {
        self.coalesce
    }

    /// 定时轮询最大次数护栏；未设置时返回 `None`。
    pub fn max_poll_count(&self) -> Option<usize> {
        self.max_polls
    }

    /// 按当前已加载记录数组判定是否应当保持轮询；未配置条件时默认返回 `true`。
    pub fn should_poll_rows(&self, rows: &[Value]) -> bool {
        self.rows_predicate.as_ref().is_none_or(|pred| pred(rows))
    }

    /// 按当前已加载单条记录判定是否应当保持轮询；未配置条件时默认返回 `true`。
    pub fn should_poll_record(&self, record: &Value) -> bool {
        self.record_predicate
            .as_ref()
            .is_none_or(|pred| pred(record))
    }

    /// 未配置任何 topic（静态或动态）且未启用定时轮询时返回 `true`。
    pub fn is_empty(&self) -> bool {
        self.topics.is_empty() && self.poll_interval.is_none()
    }
}
