//! 带元数据的 topic 成员跟踪：每个进程持有全集群被跟踪条目的副本，uid 在 topic 里第一次出现与最后一次消失时
//! 通知宿主。对应 Phoenix Presence 与 Laravel presence channel，语义与上限见 README「成员跟踪」。

use crate::members::MAX_TOPIC_NAME_BYTES;
use bytes::Bytes;
use kxed_fabric::{Reject, Uid, MAX_PAYLOAD};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// 每个跟踪条目的元数据（一段 JSON 文本）的字节上限。
pub const MAX_PRESENCE_META_BYTES: usize = 512;
/// 被跟踪 uid 的字节上限：快照条目要装进 Fabric 帧，所以比连接绑定的 `MAX_UID_BYTES` 小。
pub const MAX_TRACKED_UID_BYTES: usize = 1024;
/// 每个进程最多跟踪的 (topic, 连接) 条目数；接收端用同一个值校验对端快照，集群内取值一致。
pub const MAX_TRACKED_PRESENCES: usize = 16_384;
/// 还没交给宿主的成员变化上限：一次进程离开至多带来这么多条，积压超过它说明投递跟不上，改发全量比逐条补发便宜。
pub(crate) const MAX_PENDING_CHANGES: usize = MAX_TRACKED_PRESENCES;
/// 一帧快照条目的字节预算，给变体号、节点身份与长度前缀留出余量。
pub(crate) const ENTRIES_BYTE_BUDGET: usize = MAX_PAYLOAD - 256;

/// topic 里的一个成员：同一 uid 的多条连接合并为一个，`meta` 取各进程排序一致的第一条连接的元数据。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PresenceMember {
    pub uid: Uid,
    /// `track` 时给出的 JSON 文本，没有元数据时是 `null`。
    pub meta: Bytes,
}

impl PresenceMember {
    pub fn new(uid: Uid, meta: Bytes) -> Self {
        Self { uid, meta }
    }

    /// 按调用方的类型解析元数据。
    pub fn meta_as<T: DeserializeOwned>(&self) -> Result<T, serde_json::Error> {
        serde_json::from_slice(&self.meta)
    }
}

/// uid 级的成员变化：同一 uid 的第二条连接加入或其中一条离开都不产生变化。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PresenceChange {
    Joined(PresenceMember),
    Left(PresenceMember),
}

/// 一个 topic 的一批成员变化，对应 Phoenix 的 `presence_diff`。批内先加入后离开的 uid 相互抵消，
/// 先离开后加入的两边各有一项，所以接收方先应用 `leaves` 再应用 `joins`。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PresenceDiff {
    pub topic: Arc<str>,
    pub joins: Vec<PresenceMember>,
    pub leaves: Vec<PresenceMember>,
}

impl PresenceDiff {
    pub fn new(
        topic: impl Into<Arc<str>>,
        joins: Vec<PresenceMember>,
        leaves: Vec<PresenceMember>,
    ) -> Self {
        Self {
            topic: topic.into(),
            joins,
            leaves,
        }
    }
}

/// `topic_presence` 的结果，`members` 按 uid 字节序排列。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TopicPresence {
    pub members: Vec<PresenceMember>,
    /// 成员数超过 `limit`，`members` 只是按序的前 `limit` 个。
    pub truncated: bool,
}

/// 宿主接收成员变化，例如把它转成客户端帧投给本机的 topic 成员。`PresenceRuntime::run` 的投递任务按发生顺序串行调用，
/// 一次操作（进程离开、对端快照、连接关闭）在每个 topic 至多产生一个 diff；实现只能非阻塞入队。
pub trait TopicPresenceListener: Send + Sync + 'static {
    fn presence_changed(&self, diff: &PresenceDiff);

    /// 投递积压超过上限，`topic` 的增量已被丢弃：宿主此刻读 `topic_presence` 并把全量发给它的订阅者。
    /// 之后到达的 diff 可能与这份全量重叠，接收方按成员 id 应用即可。
    fn presence_resync(&self, topic: &str);
}

/// 一个被跟踪的 (topic, 连接) 条目，也是它在 wire 上的形状。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Tracked {
    pub(crate) topic: String,
    pub(crate) conn: u64,
    pub(crate) uid: Uid,
    pub(crate) meta: Bytes,
}

impl Tracked {
    pub(crate) fn valid(&self) -> bool {
        validate_item(&self.topic, &self.uid, &self.meta).is_ok()
    }

    /// postcard 编码长度的上界：三个长度前缀与 conn 各按 10 字节计。
    pub(crate) fn wire_cost(&self) -> usize {
        self.topic.len() + self.uid.0.len() + self.meta.len() + 40
    }
}

/// 跟踪状态的同步帧，经 `SyncFrame::Topic` 走 `KIND_PRESENCE_SYNC`。`version` 是发送方本代跟踪表的变更序号，
/// 接收方只接纳紧接着的下一个；出现缺口时缓冲后续变更并向发送方要一份快照（`Request`），快照之后重放缓冲。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum TopicFrame {
    Track {
        node: u128,
        generation: u64,
        version: u64,
        item: Tracked,
    },
    Untrack {
        node: u128,
        generation: u64,
        version: u64,
        topic: String,
        conn: u64,
    },
    /// 周期发出的当前序号，接收方据此发现漏投的尾部变更。
    Digest {
        node: u128,
        generation: u64,
        version: u64,
    },
    /// `node` 是请求方：请 `Dest` 进程把自己的跟踪表整份发给它。
    Request { node: u128, generation: u64 },
    Begin {
        node: u128,
        generation: u64,
        version: u64,
        count: u64,
    },
    Entries {
        node: u128,
        generation: u64,
        version: u64,
        items: Vec<Tracked>,
    },
    End {
        node: u128,
        generation: u64,
        version: u64,
        count: u64,
    },
}

impl TopicFrame {
    pub(crate) fn identity(&self) -> (u128, u64) {
        match self {
            Self::Track {
                node, generation, ..
            }
            | Self::Untrack {
                node, generation, ..
            }
            | Self::Digest {
                node, generation, ..
            }
            | Self::Request { node, generation }
            | Self::Begin {
                node, generation, ..
            }
            | Self::Entries {
                node, generation, ..
            }
            | Self::End {
                node, generation, ..
            } => (*node, *generation),
        }
    }

    /// 对端帧与本机 `track` 守同一组上限，本机写不进的条目也不能经对端写进副本。
    pub(crate) fn valid(&self) -> bool {
        let max = MAX_TRACKED_PRESENCES as u64;
        match self {
            Self::Track { item, .. } => item.valid(),
            Self::Untrack { topic, .. } => valid_topic(topic),
            Self::Begin { count, .. } | Self::End { count, .. } => *count <= max,
            Self::Entries { items, .. } => {
                !items.is_empty()
                    && items.len() <= MAX_TRACKED_PRESENCES
                    && items.iter().all(Tracked::valid)
            }
            Self::Digest { .. } | Self::Request { .. } => true,
        }
    }
}

fn valid_topic(topic: &str) -> bool {
    !topic.is_empty() && topic.len() <= MAX_TOPIC_NAME_BYTES
}

/// 空 topic 或空 uid 是 `NoRoute`，超限是 `TooLarge`，元数据不是 JSON 是 `Encode`（调用方的缺陷）。
pub(crate) fn validate_item(topic: &str, uid: &Uid, meta: &[u8]) -> Result<(), Reject> {
    if topic.is_empty() || uid.0.is_empty() {
        return Err(Reject::NoRoute);
    }
    if !valid_topic(topic)
        || uid.0.len() > MAX_TRACKED_UID_BYTES
        || meta.len() > MAX_PRESENCE_META_BYTES
    {
        return Err(Reject::TooLarge);
    }
    serde_json::from_slice::<serde::de::IgnoredAny>(meta).map_err(|_| Reject::Encode)?;
    Ok(())
}
