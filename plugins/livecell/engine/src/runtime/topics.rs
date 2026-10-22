//! topic 订阅索引。topic 在 mount 时确定、之后不变，push 只读这张表定位目标 page，
//! 不获取任何页锁：组件 handler 持有自身页锁时调用 push 不会自锁，一个忙碌的 page
//! 也不会拖住同一次投递里的其他 page。

use super::unwind;
use crate::{TopicAuthorizer, Viewer};
use std::collections::{HashMap, HashSet};
use tokio::time::Instant;

/// 页面的 topic 全部放行才算通过。mount 与每次 connect 都在这里 await 宿主的回调，
/// 回调返回 `Err`、panic 或到了截止时刻都按拒绝处理，不让鉴权故障变成放行。
pub(super) async fn topics_allowed(
    authorizer: &TopicAuthorizer,
    viewer: &Viewer,
    topics: &[String],
    deadline: Instant,
) -> bool {
    let checks = async {
        for topic in topics {
            match unwind::guarded(authorizer.allows(viewer, topic)).await {
                Ok(Ok(true)) => {}
                Ok(Ok(false)) => return false,
                Ok(Err(error)) => {
                    tracing::warn!(target: "kxed::livecell", topic, error = %error, "livecell topic authorizer failed; the subscription is denied");
                    return false;
                }
                Err(_) => {
                    tracing::error!(target: "kxed::livecell", topic, "livecell topic authorizer panicked; the subscription is denied");
                    return false;
                }
            }
        }
        true
    };
    tokio::time::timeout_at(deadline, checks)
        .await
        .unwrap_or(false)
}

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
}
