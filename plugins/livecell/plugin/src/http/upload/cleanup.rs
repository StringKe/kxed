//! 上传在浏览器拿到 200 之前的每条退出路径都经这里收尾：错误返回与 future
//! 被 drop（客户端断开）同样归还票据，并把已写入存储的文件交回 handler 删除。

use crate::forward::{LcOp, LcUploadRelease, LivecellForward};
use crate::mesh::OwnerId;
use kxed_livecell::{LivecellRuntime, UploadedFile, Viewer};
use std::sync::Arc;

pub(super) enum Ticket {
    Local(u64),
    Remote {
        forward: Arc<LivecellForward>,
        node: OwnerId,
        ticket: u64,
    },
}

pub(super) struct UploadCleanup {
    runtime: LivecellRuntime,
    viewer: Viewer,
    ticket: Option<Ticket>,
    written: Option<UploadedFile>,
}

impl UploadCleanup {
    pub(super) fn new(runtime: &LivecellRuntime, viewer: &Viewer, ticket: Ticket) -> Self {
        Self {
            runtime: runtime.clone(),
            viewer: viewer.clone(),
            ticket: Some(ticket),
            written: None,
        }
    }

    pub(super) fn written(&mut self, file: &UploadedFile) {
        self.written = Some(file.clone());
    }

    /// owner 的 commit 无论成败都已把票据取走，不必再发 release。
    pub(super) fn ticket_consumed(&mut self) {
        self.ticket = None;
    }

    /// 200 即将发出：文件的引用方从此是浏览器，不再由这里删除。
    pub(super) fn delivered(mut self) {
        self.ticket = None;
        self.written = None;
    }
}

impl Drop for UploadCleanup {
    fn drop(&mut self) {
        let written = self.written.take();
        let remote = match self.ticket.take() {
            Some(Ticket::Local(ticket)) => {
                self.runtime.upload_release(ticket);
                None
            }
            Some(Ticket::Remote {
                forward,
                node,
                ticket,
            }) => Some((forward, node, ticket)),
            None => None,
        };
        if remote.is_none() && written.is_none() {
            return;
        }
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            tracing::warn!("Livecell upload cleanup skipped outside a Tokio runtime");
            return;
        };
        let runtime = self.runtime.clone();
        let viewer = self.viewer.clone();
        handle.spawn(async move {
            if let Some((forward, node, ticket)) = remote {
                release_remote(&forward, node, ticket, &viewer).await;
            }
            if let Some(file) = written {
                let token = file.token.clone();
                let discarded = crate::as_viewer(&viewer, runtime.upload_discard(file, &viewer));
                if let Err(error) = discarded.await {
                    tracing::warn!(token = %token, error = %error, "Livecell upload discard failed");
                }
            }
        });
    }
}

async fn release_remote(forward: &LivecellForward, node: OwnerId, ticket: u64, viewer: &Viewer) {
    let Ok(payload) = serde_json::to_vec(&LcUploadRelease { ticket }) else {
        return;
    };
    match forward
        .ask_owner(node, LcOp::UploadRelease, viewer, payload.into())
        .await
    {
        Ok((reply, _)) => forward.record_reply(LcOp::UploadRelease, &reply),
        Err(failure) => forward.record_failure(LcOp::UploadRelease, &failure),
    }
}
