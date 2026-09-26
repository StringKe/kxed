//! 大响应的分块拉取：owner 侧暂存条目按滑动窗口取回并重组，整条拉取受
//! 单独的总预算约束，超时按 MeshAskError::Timeout 一次收口。

pub(super) mod stage;

use super::wire::{ForwardWireError, LcReply, LC_MAX_STREAM_CHUNKS};
use super::{ForwardFailure, LcOp, LivecellForward};
use crate::mesh::{MeshAskError, OwnerId};
use bytes::{Bytes, BytesMut};
use futures_util::StreamExt;
use kxed_livecell::Viewer;
use std::time::Duration;

impl LivecellForward {
    pub(crate) async fn fetch_stream(
        &self,
        node: OwnerId,
        reply: &LcReply,
        viewer: &Viewer,
    ) -> Result<(u16, Option<String>, Bytes), ForwardFailure> {
        let LcReply::Stream {
            http_status,
            session,
            stream,
            chunks,
            ..
        } = reply
        else {
            return Err(ForwardFailure::Wire(ForwardWireError::Payload));
        };
        // chunks 直接决定一次定长分配：诚实路径永远远低于上限，越界的计数只
        // 可能来自畸形或敌意的 reply 头，必须在分配之前 fail-closed。
        if *chunks == 0 || *chunks > LC_MAX_STREAM_CHUNKS {
            return Err(ForwardFailure::Wire(ForwardWireError::Payload));
        }
        let mut slots: Vec<Option<Bytes>> = vec![None; *chunks as usize];
        let this = &self;
        let requests = (0..*chunks).map(|index| async move {
            let op = LcOp::Fetch {
                stream: *stream,
                index,
            };
            let result = this.ask_owner(node, op, viewer, Bytes::new()).await;
            // 与 ask_socket 记下的 fetch 耗时成对：否则接入侧的平均时延没有分母。
            this.record_socket_reply(op, &result);
            (index, result)
        });
        let mut buffered =
            futures_util::stream::iter(requests).buffer_unordered(this.stream_window);
        // 单轮 ask 的 timeout 不约束整条多轮拉取：没有总预算时 205 个块可以合法地
        // 拖过浏览器 8s 命令超时，也拖过 owner 侧暂存条目的 STREAM_TTL。
        let collected = tokio::time::timeout(self.stream_budget(), async {
            while let Some((index, result)) = buffered.next().await {
                let (_, chunk) = result?;
                slots[index as usize] = Some(chunk);
            }
            Ok::<(), ForwardFailure>(())
        })
        .await;
        match collected {
            Ok(result) => result?,
            Err(_) => return Err(ForwardFailure::Ask(MeshAskError::Timeout)),
        }
        if slots.iter().any(Option::is_none) {
            return Err(ForwardFailure::Ask(MeshAskError::Interrupted));
        }
        let mut body = BytesMut::new();
        for chunk in slots.into_iter().flatten() {
            body.extend_from_slice(&chunk);
        }
        Ok((*http_status, session.clone(), body.freeze()))
    }

    /// 整条 fetch_stream 的总预算：owner 侧暂存条目按 STREAM_TTL 淘汰，
    /// 超过它继续拉只会拿到 StreamGone，不如按 Timeout 一次收口。
    fn stream_budget(&self) -> Duration {
        self.timeout.max(stage::STREAM_TTL)
    }
}
