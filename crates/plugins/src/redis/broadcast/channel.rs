//! 广播频道命名与 Redis Cluster hash tag 隔离。

use super::BroadcastError;
use crate::redis::tagged_key;
use std::fmt;

const BROADCAST_PREFIX: &str = "kxed:broadcast";
const DEFAULT_SLUG: &str = "default";

/// 按应用 slug 与主题派生统一广播频道名：`kxed:broadcast:{slug}:{topic}`。
/// 未配置应用 slug/name（或仅含空白）时回退 `default`。
pub fn broadcast_channel_name(slug: Option<&str>, topic: &str) -> String {
    let scope = normalize_slug(slug);
    let clean_topic = topic.trim();
    format!("{BROADCAST_PREFIX}:{scope}:{clean_topic}")
}

/// 经校验的跨进程广播频道名，同时维护单机频道名与 Cluster Sharded Pub/Sub 带 hash tag 频道名。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct BroadcastChannelName {
    slug: String,
    topic: String,
    channel: String,
    sharded_channel: String,
}

impl BroadcastChannelName {
    /// 构造并校验广播频道名；`topic` 为空或仅含空白时返回 [`BroadcastError::InvalidTopic`]。
    pub fn new(slug: Option<&str>, topic: &str) -> Result<Self, BroadcastError> {
        let clean_topic = topic.trim();
        if clean_topic.is_empty() {
            return Err(BroadcastError::InvalidTopic(
                "broadcast topic must not be empty".to_owned(),
            ));
        }
        let scope = normalize_slug(slug).to_owned();
        let channel = format!("{BROADCAST_PREFIX}:{scope}:{clean_topic}");
        let tag = format!("{scope}:{clean_topic}");
        let sharded_channel = tagged_key(BROADCAST_PREFIX, &tag, "");
        Ok(Self {
            slug: scope,
            topic: clean_topic.to_owned(),
            channel,
            sharded_channel,
        })
    }

    /// 归一化后的应用命名空间（默认 `default`）。
    pub fn slug(&self) -> &str {
        &self.slug
    }

    /// 归一化后的业务主题名。
    pub fn topic(&self) -> &str {
        &self.topic
    }

    /// 标准频道名：`kxed:broadcast:{slug}:{topic}`（单机/Valkey 与兼容回退使用）。
    pub fn channel(&self) -> &str {
        &self.channel
    }

    /// Redis Cluster Sharded Pub/Sub 频道名：`kxed:broadcast:{<escaped slug:topic>}`。
    pub fn sharded_channel(&self) -> &str {
        &self.sharded_channel
    }

    /// 按当前是否使用 Sharded Pub/Sub 返回线上频道名。
    pub fn wire_channel(&self, sharded: bool) -> &str {
        if sharded {
            self.sharded_channel()
        } else {
            self.channel()
        }
    }
}

impl AsRef<str> for BroadcastChannelName {
    fn as_ref(&self) -> &str {
        self.channel()
    }
}

impl fmt::Display for BroadcastChannelName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.channel())
    }
}

fn normalize_slug(slug: Option<&str>) -> &str {
    slug.map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(DEFAULT_SLUG)
}
