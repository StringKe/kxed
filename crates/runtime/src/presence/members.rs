//! 集群级 topic 成员查询：各进程只知道本机连接加入了哪些 topic，查询时向每个 live 成员 ask 一次本机成员再合并。语义与上限见 README「topic 成员查询」。

use crate::fabric::{KIND_PRESENCE_SYNC, MAX_PAYLOAD, Uid};
use bytes::Bytes;
use kxed_core::{AppErr, CallFailure, FailureClass, StatusCode, call_failure_error_of};
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// Presence 控制帧只走 tell，ask 模式的 `KIND_PRESENCE_SYNC` 只承载成员查询，不另占 wire kind。
pub const TOPIC_MEMBERS_KIND: u16 = KIND_PRESENCE_SYNC;
/// 一次查询返回的 uid 上限，也是 `limit` 的取值上限。
pub const MAX_TOPIC_MEMBERS: usize = 1024;
/// 查询里 topic 名的字节上限。
pub const MAX_TOPIC_NAME_BYTES: usize = 1024;
/// 等待单个对端应答的默认期限，超时的对端计入 `TopicMembers::unreachable`。
pub const TOPIC_MEMBERS_DEADLINE: Duration = Duration::from_secs(2);
/// 应答要装进一个 Fabric 帧，给 postcard 的长度前缀与 `truncated` 留出余量。
const REPLY_BYTE_BUDGET: usize = MAX_PAYLOAD - 64;
/// 成员查询发往对端的在途 ask 总数上限，也是有对端时的在途查询数上限；没有对端的查询只读本机，不占名额。
/// ask 槽是全进程共用的 `ASK_SLOTS` 张表，这里至多占 1/16，Resident、Task 与 Livecell 转发不会因成员查询拿不到槽。
pub const MAX_CONCURRENT_TOPIC_MEMBER_QUERIES: usize = 64;
const _: () = assert!(MAX_CONCURRENT_TOPIC_MEMBER_QUERIES * 16 <= crate::fabric::ASK_SLOTS);
/// 单个查询至少要拿到的并发窗口：成员上限 32 时至多 31 个对端，最坏 4 批，按默认期限约 8 秒。
const MIN_ASK_WINDOW: usize = 8;

/// 查询的对端 ask 并发窗口：能拿到的名额不足 `min(对端数, MIN_ASK_WINDOW)` 时返回 `None`（Busy），没有对端时为 0。
pub(crate) fn ask_window(peers: usize, available: usize) -> Option<usize> {
    let wanted = peers.min(MAX_CONCURRENT_TOPIC_MEMBER_QUERIES);
    let window = wanted.min(available);
    (window >= wanted.min(MIN_ASK_WINDOW)).then_some(window)
}

/// 宿主提供本进程的 topic 成员：在 `topic` 里至少有一条连接的 uid，最多返回 `limit` 个。
/// Presence 会再按本机连接表剔除 termination 窗口里的 uid。
pub trait TopicMemberSource: Send + Sync + 'static {
    fn topic_members_local(&self, topic: &str, limit: usize) -> Vec<Uid>;
}

/// 一次集群级成员查询的结果。`uids` 按字节序排列且去重。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct TopicMembers {
    pub uids: Vec<Uid>,
    /// 成员数超过 `limit`，或某个进程的应答达到单帧字节上限，`uids` 只是其中一部分。
    pub truncated: bool,
    /// 期限内没有给出有效应答的 live 成员数；它们名下的成员不在 `uids` 里。
    pub unreachable: usize,
}

impl TopicMembers {
    pub fn is_complete(&self) -> bool {
        !self.truncated && self.unreachable == 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum TopicMembersError {
    #[error("topic name is empty or longer than {MAX_TOPIC_NAME_BYTES} bytes")]
    InvalidTopic,
    #[error("limit must be between 1 and {MAX_TOPIC_MEMBERS}")]
    InvalidLimit,
    #[error(
        "topic member queries already hold the budget of {MAX_CONCURRENT_TOPIC_MEMBER_QUERIES} in-flight peer asks"
    )]
    Busy,
}

impl CallFailure for TopicMembersError {
    fn code(&self) -> &'static str {
        match self {
            Self::InvalidTopic => "presence_invalid_topic",
            Self::InvalidLimit => "presence_invalid_limit",
            Self::Busy => "presence_topic_members_busy",
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::InvalidTopic | Self::InvalidLimit => FailureClass::Settled,
            Self::Busy => FailureClass::NotExecuted,
        }
    }
}

/// 参数非法与 `CronReadError::InvalidLimit` 同一口径为 400；满额时查询没有发出，503 可重试。
impl From<TopicMembersError> for AppErr {
    fn from(error: TopicMembersError) -> Self {
        let status = match error {
            TopicMembersError::InvalidTopic | TopicMembersError::InvalidLimit => {
                StatusCode::BAD_REQUEST
            }
            TopicMembersError::Busy => StatusCode::SERVICE_UNAVAILABLE,
        };
        call_failure_error_of(&error, status)
    }
}

pub(crate) fn validate_topic(topic: &str) -> Result<(), TopicMembersError> {
    if topic.is_empty() || topic.len() > MAX_TOPIC_NAME_BYTES {
        return Err(TopicMembersError::InvalidTopic);
    }
    Ok(())
}

pub(crate) fn validate(topic: &str, limit: usize) -> Result<(), TopicMembersError> {
    validate_topic(topic)?;
    if limit == 0 || limit > MAX_TOPIC_MEMBERS {
        return Err(TopicMembersError::InvalidLimit);
    }
    Ok(())
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct MembersQuery {
    pub(crate) topic: String,
    pub(crate) limit: u32,
}

#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct MembersReply {
    pub(crate) uids: Vec<Uid>,
    pub(crate) truncated: bool,
}

pub(crate) fn encode_query(topic: &str, limit: usize) -> Bytes {
    let query = MembersQuery {
        topic: topic.to_owned(),
        limit: limit as u32,
    };
    Bytes::from(postcard::to_stdvec(&query).expect("topic members query encodes"))
}

/// 对端发来的查询同样要过本机上限，越界的查询不执行。
pub(crate) fn decode_query(payload: &[u8]) -> Option<MembersQuery> {
    let (query, rest) = postcard::take_from_bytes::<MembersQuery>(payload).ok()?;
    let valid = rest.is_empty() && validate(&query.topic, query.limit as usize).is_ok();
    valid.then_some(query)
}

/// 累计字节达到单帧预算时截断，应答一定装得进一个 Fabric 帧；`uids` 已按 limit 截好。
pub(crate) fn encode_reply(uids: Vec<Uid>, truncated: bool) -> Bytes {
    let mut reply = MembersReply {
        uids: Vec::with_capacity(uids.len()),
        truncated,
    };
    let mut bytes = 0usize;
    for uid in uids {
        // 长度前缀至多 10 字节（u64 varint），按上界计。
        let cost = uid.0.len() + 10;
        if bytes + cost > REPLY_BYTE_BUDGET {
            reply.truncated = true;
            break;
        }
        bytes += cost;
        reply.uids.push(uid);
    }
    Bytes::from(postcard::to_stdvec(&reply).expect("topic members reply encodes"))
}

pub(crate) fn decode_reply(payload: &[u8], limit: usize) -> Option<MembersReply> {
    let (reply, rest) = postcard::take_from_bytes::<MembersReply>(payload).ok()?;
    (rest.is_empty() && reply.uids.len() <= limit).then_some(reply)
}

/// fuzz 入口：同一段字节分别按查询与应答解码，解码成功的再编码后必须得到同一个值。
#[doc(hidden)]
pub fn fuzz_topic_members_wire(data: &[u8]) -> bool {
    let query = decode_query(data).inspect(|query| {
        let again = decode_query(&encode_query(&query.topic, query.limit as usize));
        assert_eq!(again.as_ref(), Some(query));
    });
    let reply = decode_reply(data, MAX_TOPIC_MEMBERS).inspect(|reply| {
        let encoded = encode_reply(reply.uids.clone(), reply.truncated);
        let again = decode_reply(&encoded, MAX_TOPIC_MEMBERS).expect("re-encoded reply decodes");
        assert!(again.uids.len() <= reply.uids.len() && reply.uids.starts_with(&again.uids));
    });
    query.is_some() || reply.is_some()
}
