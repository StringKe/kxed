//! 上传在浏览器拿到 200 之前的每条退出路径都经这里收尾：错误返回与 future
//! 被 drop（客户端断开）同样归还票据，并把已写入存储的文件交回 handler 删除。

use crate::forward::{LcOp, LcUploadRelease, LivecellForward};
use crate::mesh::OwnerId;
use kxed_core::plugin::PluginTasks;
use kxed_livecell::{LivecellRuntime, UploadedFile, Viewer};
use std::sync::{Arc, Mutex};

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
    tasks: PluginTasks,
    viewer: Viewer,
    ticket: Option<Ticket>,
    written: Option<UploadedFile>,
}

impl UploadCleanup {
    pub(super) fn new(
        runtime: &LivecellRuntime,
        tasks: &PluginTasks,
        viewer: &Viewer,
        ticket: Ticket,
    ) -> Self {
        Self {
            runtime: runtime.clone(),
            tasks: tasks.clone(),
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
        let pending = Arc::new(Mutex::new(Some(PendingCleanup {
            runtime: self.runtime.clone(),
            viewer: self.viewer.clone(),
            remote,
            written,
        })));
        // 登记进 plugin task group：Livecell drain 在 transport 关完连接之后按剩余窗口 join 它，
        // 进程退出前慢存储上的删除不会被 Tokio runtime 静默丢弃。
        let tracked = pending.clone();
        let admitted = self.tasks.spawn("livecell-upload-cleanup", async move {
            let taken = tracked.lock().expect("Livecell upload cleanup").take();
            if let Some(cleanup) = taken {
                cleanup.run().await;
            }
            Ok(())
        });
        if admitted.is_err() {
            // task group 已停止接纳或满额：spawn 失败时 future 未被 poll，清理数据仍在槽位里。
            if let Some(cleanup) = pending.lock().expect("Livecell upload cleanup").take() {
                handle.spawn(cleanup.run());
            }
        }
    }
}

struct PendingCleanup {
    runtime: LivecellRuntime,
    viewer: Viewer,
    remote: Option<(Arc<LivecellForward>, OwnerId, u64)>,
    written: Option<UploadedFile>,
}

impl PendingCleanup {
    async fn run(self) {
        let Self {
            runtime,
            viewer,
            remote,
            written,
        } = self;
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
