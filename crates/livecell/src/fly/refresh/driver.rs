//! 自动刷新内部状态机：管理 mount 期 topic 解析与订阅、合并窗口一次性 flush 流、
//! 周期 poll 流以及交互忙态下的延后补刷。

use super::{DEFAULT_REFRESH_COALESCE, RefreshPolicy};
use crate::{EventCtx, MountCtx, StreamItem, StreamSpec};
use futures_util::stream;
use serde_json::Value;
use std::time::Duration;

const FLUSH_SUFFIX: &str = ".flush";
const POLL_SUFFIX: &str = ".poll";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RefreshTick {
    Ignored,
    Deferred,
    Reload,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct RefreshDriver {
    policy: Option<RefreshPolicy>,
    topics: Vec<String>,
    flush_open: bool,
    dirty: bool,
    deferred: bool,
    polls: usize,
}

impl RefreshDriver {
    pub(crate) fn new(policy: Option<RefreshPolicy>) -> Self {
        Self {
            policy,
            topics: Vec::new(),
            flush_open: false,
            dirty: false,
            deferred: false,
            polls: 0,
        }
    }

    pub(crate) fn policy(&self) -> Option<&RefreshPolicy> {
        self.policy.as_ref()
    }

    pub(crate) fn mount(&mut self, ctx: &mut MountCtx<'_>) {
        self.topics.clear();
        self.flush_open = false;
        self.dirty = false;
        self.deferred = false;
        self.polls = 0;

        let Some(policy) = self.policy.as_ref() else {
            return;
        };
        self.topics = policy.resolve_topics(ctx.viewer());
        for topic in &self.topics {
            ctx.subscribe(topic.clone());
        }
    }

    pub(crate) fn on_topic(&mut self, topic: &str, ctx: &mut EventCtx<'_>, prefix: &str) -> bool {
        if topic.is_empty() || !self.topics.iter().any(|entry| entry == topic) {
            return false;
        }
        ctx.skip_render();
        self.dirty = true;
        if !self.flush_open {
            self.flush_open = true;
            let window = self
                .policy
                .as_ref()
                .map_or(DEFAULT_REFRESH_COALESCE, RefreshPolicy::coalesce_window);
            let close = stream::once(async move {
                tokio::time::sleep(window).await;
                Ok(Value::Null)
            });
            ctx.start_stream(StreamSpec::new(format!("{prefix}{FLUSH_SUFFIX}"), close));
        }
        true
    }

    pub(crate) fn streams(&self, prefix: &str, poll_active: bool) -> Vec<StreamSpec> {
        let Some(policy) = self.policy.as_ref() else {
            return Vec::new();
        };
        if !poll_active || !self.has_poll_budget(policy) {
            return Vec::new();
        }
        let Some(interval) = policy.poll_interval() else {
            return Vec::new();
        };
        vec![StreamSpec::new(
            format!("{prefix}{POLL_SUFFIX}"),
            ticker(interval),
        )]
    }

    pub(crate) fn on_stream(&mut self, prefix: &str, item: &StreamItem, busy: bool) -> RefreshTick {
        let Some(suffix) = item.key().strip_prefix(prefix) else {
            return RefreshTick::Ignored;
        };
        match suffix {
            FLUSH_SUFFIX => {
                self.flush_open = false;
                if !self.dirty {
                    return RefreshTick::Ignored;
                }
                self.dirty = false;
                if busy {
                    self.deferred = true;
                    RefreshTick::Deferred
                } else {
                    self.deferred = false;
                    RefreshTick::Reload
                }
            }
            POLL_SUFFIX => {
                if busy {
                    self.deferred = true;
                    RefreshTick::Deferred
                } else {
                    self.polls = self.polls.saturating_add(1);
                    self.deferred = false;
                    RefreshTick::Reload
                }
            }
            _ => RefreshTick::Ignored,
        }
    }

    pub(crate) fn take_deferred(&mut self, busy: bool) -> bool {
        if busy || !self.deferred {
            return false;
        }
        self.deferred = false;
        true
    }

    pub(crate) fn reset_polls(&mut self) {
        self.polls = 0;
    }

    fn has_poll_budget(&self, policy: &RefreshPolicy) -> bool {
        policy
            .max_poll_count()
            .is_none_or(|limit| self.polls < limit)
    }
}

fn ticker(interval: Duration) -> impl futures_util::Stream<Item = crate::LiveResult<Value>> + Send {
    stream::unfold((), move |()| async move {
        tokio::time::sleep(interval).await;
        Some((Ok(Value::Null), ()))
    })
}
