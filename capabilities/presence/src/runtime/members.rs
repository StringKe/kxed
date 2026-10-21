use super::PresenceRuntime;
use crate::members::{
    ask_window, decode_query, decode_reply, encode_query, encode_reply, validate,
    TopicMemberSource, TopicMembers, TopicMembersError, TOPIC_MEMBERS_KIND,
};
use bytes::Bytes;
use futures_util::StreamExt;
use kxed_fabric::{AskError, AskHandlerError, Dest, NodeId, Uid};
use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::time::Duration;

const INVALID_QUERY: &[u8] = b"invalid topic members query";

impl PresenceRuntime {
    /// 本机成员直接读，其余 live 成员各 ask 一次，同时在途的至多为本查询拿到的窗口；没在 `deadline` 内给出有效应答的成员
    /// 只计数，不重试。runtime 关闭后返回空结果，与在线查询一致；有对端而进程级 ask 预算拿不到最小窗口时不排队，返回 `Busy`。
    pub async fn topic_members(
        &self,
        topic: &str,
        source: &dyn TopicMemberSource,
        limit: usize,
        deadline: Duration,
    ) -> Result<TopicMembers, TopicMembersError> {
        validate(topic, limit)?;
        if self.closed.load(Ordering::Acquire) {
            return Ok(TopicMembers::default());
        }
        let local_id = self.fabric.local_id();
        let peers: Vec<_> = self
            .fabric
            .live_nodes()
            .into_iter()
            .filter(|node| *node != local_id)
            .collect();
        let replies = self.ask_peers(peers, topic, limit, deadline).await?;
        let (local, truncated) = self.live_local_members(topic, source, limit);
        let mut members = TopicMembers {
            truncated,
            ..TopicMembers::default()
        };
        let mut seen: HashSet<Uid> = local.into_iter().collect();
        for reply in replies {
            match reply.ok().and_then(|bytes| decode_reply(&bytes, limit)) {
                Some(reply) => {
                    members.truncated |= reply.truncated;
                    seen.extend(reply.uids);
                }
                None => members.unreachable += 1,
            }
        }
        let mut uids: Vec<Uid> = seen.into_iter().collect();
        uids.sort_unstable_by(|left, right| left.0.cmp(&right.0));
        if uids.len() > limit {
            uids.truncate(limit);
            members.truncated = true;
        }
        members.uids = uids;
        Ok(members)
    }

    async fn ask_peers(
        &self,
        peers: Vec<NodeId>,
        topic: &str,
        limit: usize,
        deadline: Duration,
    ) -> Result<Vec<Result<Bytes, AskError>>, TopicMembersError> {
        if peers.is_empty() {
            return Ok(Vec::new());
        }
        let available = self.member_queries.available_permits();
        let window = ask_window(peers.len(), available).ok_or(TopicMembersError::Busy)?;
        let Ok(_permits) = self.member_queries.try_acquire_many(window as u32) else {
            return Err(TopicMembersError::Busy);
        };
        let query = encode_query(topic, limit);
        Ok(futures_util::stream::iter(peers)
            .map(|node| {
                self.fabric.ask(
                    Dest::Node(node),
                    TOPIC_MEMBERS_KIND,
                    query.clone(),
                    deadline,
                )
            })
            .buffer_unordered(window)
            .collect()
            .await)
    }

    /// 回答对端的成员查询。越界或无法解码的查询返回 handler 错误，对端把本机计入 `unreachable`。
    pub fn answer_topic_members(
        &self,
        payload: &[u8],
        source: &dyn TopicMemberSource,
    ) -> Result<Bytes, AskHandlerError> {
        let query = decode_query(payload)
            .ok_or(AskHandlerError::Handler(Bytes::from_static(INVALID_QUERY)))?;
        let limit = query.limit as usize;
        if self.closed.load(Ordering::Acquire) {
            return Ok(encode_reply(Vec::new(), false));
        }
        let (live, truncated) = self.live_local_members(&query.topic, source, limit);
        Ok(encode_reply(live, truncated))
    }

    /// 向宿主多要一个：拿满 `limit + 1` 个就说明还有更多，即使其中有 uid 随后被剔除也按截断报告。
    /// termination 窗口里的 uid 按离线剔除，与 `is_online_local` 同一口径。
    fn live_local_members(
        &self,
        topic: &str,
        source: &dyn TopicMemberSource,
        limit: usize,
    ) -> (Vec<Uid>, bool) {
        let candidates = source.topic_members_local(topic, limit + 1);
        let mut truncated = candidates.len() > limit;
        let mut seen = HashSet::new();
        let mut live: Vec<Uid> = candidates
            .into_iter()
            .filter(|uid| self.conns.has_live(uid) && seen.insert(uid.clone()))
            .collect();
        if live.len() > limit {
            live.truncate(limit);
            truncated = true;
        }
        (live, truncated)
    }
}
