//! 大响应的分块拉取：owner 侧暂存条目按滑动窗口取回并重组，整条拉取受
//! 单独的总预算约束，超时按 MeshAskError::Timeout 一次收口。

pub(super) mod stage;
#[cfg(test)]
mod tests;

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
        // 拖过浏览器 8s 命令超时，也拖过 owner 侧暂存条目的寿命。
        let collected = tokio::time::timeout(fetch_budget(self.timeout), async {
            while let Some((index, result)) = buffered.next().await {
                // 暂存条目过期时 owner 正常回一条 Busy 加错误 JSON：只有 200 Inline
                // 才是分块，其余回程拼进去就是一份混入错误文本的损坏响应。
                let chunk = match result? {
                    (
                        LcReply::Inline {
                            http_status: 200, ..
                        },
                        chunk,
                    ) => chunk,
                    _ => return Err(ForwardFailure::Ask(MeshAskError::Interrupted)),
                };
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
}

/// 整条 fetch_stream 的最低总预算，单轮 ask timeout 更大时取后者。
const FETCH_BUDGET_FLOOR: Duration = Duration::from_secs(10);

fn fetch_budget(timeout: Duration) -> Duration {
    timeout.max(FETCH_BUDGET_FLOOR)
}

/// owner 侧暂存条目的寿命：接入侧收到 Stream 回程后才开始计拉取预算，
/// 回程本身最多再占一次 ask timeout，寿命短于两者之和就会在预算内过期。
pub(super) fn stage_ttl(timeout: Duration) -> Duration {
    fetch_budget(timeout) + timeout
}
