//! 在线状态与主题成员跟踪能力：维护单持有者 LWW 在线路由表、连接绑定与单点登录抢占、跨节点快照反熵收敛以及主题成员查询与实时状态跟踪。

#![cfg_attr(docsrs, feature(doc_cfg))]

mod broadcast;
mod config;
mod connections;
mod frame;
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub mod fuzz_entry;
mod handler;
mod members;
mod plugin;
mod runtime;
mod sync;
mod tracking;
mod types;

pub use broadcast::BroadcastError;
pub use config::PresenceConfig;
pub use connections::ConnMap;
pub use frame::{
    ClientFrame, EventFrameState, FrameDeliveryError, FrameJsonError, FrameRetentionLease,
    FrameSendError, FrameSink, FrameValidator,
};
pub use handler::PresenceHandler;
pub use members::{
    fuzz_topic_members_wire, TopicMemberSource, TopicMembers, TopicMembersError,
    MAX_CONCURRENT_TOPIC_MEMBER_QUERIES, MAX_TOPIC_MEMBERS, MAX_TOPIC_NAME_BYTES,
    TOPIC_MEMBERS_DEADLINE, TOPIC_MEMBERS_KIND,
};
pub use plugin::{PresencePlugin, PresenceService};
pub use runtime::PresenceRuntime;
pub use tracking::{
    PresenceDiff, PresenceMember, TopicPresence, TopicPresenceListener, MAX_PRESENCE_META_BYTES,
    MAX_TRACKED_PRESENCES, MAX_TRACKED_UID_BYTES,
};
pub use types::{
    PresenceShutdownError, PresenceStartError, CONNECTION_OUTBOUND_CAPACITY, MAX_UID_BYTES,
};

/// 将底层 [`kxed_fabric::UserPushError`] 映射为内核层的 [`kxed_core::PushError`]；无法确认投递结局的错误统一归为 `Unconfirmed`。
pub fn push_error(error: kxed_fabric::UserPushError) -> kxed_core::PushError {
    match error {
        kxed_fabric::UserPushError::Rejected(reject) => kxed_core::PushError::Rejected(reject),
        _ => kxed_core::PushError::Unconfirmed,
    }
}

#[cfg(test)]
mod tests;

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
mod readme_examples {}
