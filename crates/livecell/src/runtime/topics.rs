//! topic 订阅索引。topic 在 mount 时确定、之后不变，push 只读这张表定位目标 page，不获取任何页锁：组件 handler 持有自身页锁时调用 push 不会自锁，一个忙碌的 page 也不会拖住同一次投递里的其他 page。

use super::LivecellRuntime;
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub(super) struct TopicIndex {
    /// topic -> page -> session。
    subscribers: HashMap<String, HashMap<String, String>>,
    by_page: HashMap<String, Vec<String>>,
}

impl TopicIndex {
    pub(super) fn insert(&mut self, page: &str, session: &str, topics: &[String]) {
        for topic in topics {
            self.subscribers
                .entry(topic.clone())
                .or_default()
                .insert(page.to_string(), session.to_string());
        }
        self.by_page.insert(page.to_string(), topics.to_vec());
    }

    pub(super) fn remove(&mut self, page: &str) {
        for topic in self.by_page.remove(page).unwrap_or_default() {
            if let Some(pages) = self.subscribers.get_mut(&topic) {
                pages.remove(page);
                if pages.is_empty() {
                    self.subscribers.remove(&topic);
                }
            }
        }
    }

    /// mount 时登记的 topic；page 已摘除时为空，connect 随后在页锁内按退役处理。
    pub(super) fn topics_of(&self, page: &str) -> Vec<String> {
        self.by_page.get(page).cloned().unwrap_or_default()
    }

    pub(super) fn clear(&mut self) {
        self.subscribers.clear();
        self.by_page.clear();
    }

    /// 订阅了 `topic` 的 page，按所属 session 分组。
    pub(super) fn subscribers(&self, topic: &str) -> HashMap<String, HashSet<String>> {
        let mut targets: HashMap<String, HashSet<String>> = HashMap::new();
        for (page, session) in self.subscribers.get(topic).into_iter().flatten() {
            targets
                .entry(session.clone())
                .or_default()
                .insert(page.clone());
        }
        targets
    }

    /// 全部订阅了 topic 的 page，按所属 session 分组。
    pub(super) fn all_subscribers(&self) -> HashMap<String, HashSet<String>> {
        let mut targets: HashMap<String, HashSet<String>> = HashMap::new();
        for pages in self.subscribers.values() {
            for (page, session) in pages {
                targets
                    .entry(session.clone())
                    .or_default()
                    .insert(page.clone());
            }
        }
        targets
    }
}

impl LivecellRuntime {
    /// 跨节点 relay 检出序号缺口：受影响页面各回一条 `topic_lagged`，浏览器重拉整页。
    pub fn mark_topic_lagged(&self, topic: &str) {
        let targets = self
            .inner
            .topics
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .subscribers(topic);
        self.inner.notify_lagged_pages(targets);
    }

    /// 不按 topic 定位的 relay 缺口：全部页面按落后处理。
    pub fn mark_all_pages_lagged(&self) {
        let targets = self
            .inner
            .topics
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .all_subscribers();
        self.inner.notify_lagged_pages(targets);
    }
}
