//! 上传在浏览器拿到 200 之前的每条退出路径都经这里收尾：错误返回与 future 被 drop（客户端断开）同样归还票据，并把已写入存储的文件交回 handler 删除。

use crate::livecell::forward::{LcOp, LcUploadRelease, LivecellForward};
use crate::livecell::mesh::OwnerId;
use kxed_core::plugin::PluginTasks;
use kxed_livecell::{LivecellRuntime, UploadedFile, Viewer};
use std::sync::{Arc, Mutex};
use tokio::sync::Semaphore;

/// 上传与命令共用 plugin task group：handler 由 engine 的在途名额约束，cleanup 在请求放弃时产生并另设同等大小名额，存储挂起时两者合计不占满命令的 task 名额。
#[derive(Clone)]
pub(crate) struct UploadTasks {
    pub(super) tasks: PluginTasks,
    cleanups: Arc<Semaphore>,
}

impl UploadTasks {
    pub(crate) fn new(tasks: PluginTasks, max_cleanups: usize) -> Self {
        Self {
            tasks,
            cleanups: Arc::new(Semaphore::new(max_cleanups)),
        }
    }
}

pub(super) enum Ticket {
    Local(u64),
    /// 远端票据按申请时的 nonce 归还：票据申请的回复丢失时接入节点不知道票据号。
    Remote {
        forward: Arc<LivecellForward>,
        node: OwnerId,
        nonce: String,
    },
}

/// handler task 与请求共享的已写文件槽位：请求先放弃时由 handler task 交回删除，否则由 UploadCleanup 在退出时交回；两边在同一把锁下判定，文件不漏删也不重复删。
#[derive(Clone, Default)]
pub(super) struct WrittenSlot(Arc<Mutex<Written>>);

#[derive(Default)]
struct Written {
    file: Option<UploadedFile>,
    abandoned: bool,
}

impl WrittenSlot {
    /// 返回 `Some` 表示请求已经放弃，调用方负责把文件交回删除。
    pub(super) fn adopt(&self, file: &UploadedFile) -> Option<UploadedFile> {
        let mut written = self.0.lock().expect("Livecell upload written slot");
        if written.abandoned {
            return Some(file.clone());
        }
        written.file = Some(file.clone());
        None
    }

    fn abandon(&self) -> Option<UploadedFile> {
        let mut written = self.0.lock().expect("Livecell upload written slot");
        written.abandoned = true;
        written.file.take()
    }

    fn clear(&self) {
        self.0.lock().expect("Livecell upload written slot").file = None;
    }
}

pub(super) struct UploadCleanup {
    runtime: LivecellRuntime,
    tasks: UploadTasks,
    viewer: Viewer,
    ticket: Option<Ticket>,
    written: WrittenSlot,
}

impl UploadCleanup {
    pub(super) fn new(
        runtime: &LivecellRuntime,
        tasks: &UploadTasks,
        viewer: &Viewer,
        ticket: Ticket,
    ) -> Self {
        Self {
            runtime: runtime.clone(),
            tasks: tasks.clone(),
            viewer: viewer.clone(),
            ticket: Some(ticket),
            written: WrittenSlot::default(),
        }
    }

    pub(super) fn written_slot(&self) -> WrittenSlot {
        self.written.clone()
    }

    /// owner 的 commit 无论成败都已把票据取走，不必再发 release。
    pub(super) fn ticket_consumed(&mut self) {
        self.ticket = None;
    }

    /// 200 即将发出：文件的引用方从此是浏览器，不再由这里删除。
    pub(super) fn delivered(mut self) {
        self.ticket = None;
        self.written.clear();
    }
}

impl Drop for UploadCleanup {
    fn drop(&mut self) {
        let written = self.written.abandon();
        let remote = match self.ticket.take() {
            Some(Ticket::Local(ticket)) => {
                self.runtime.upload_release(ticket);
                None
            }
            Some(Ticket::Remote {
                forward,
                node,
                nonce,
            }) => Some((forward, node, nonce)),
            None => None,
        };
        if remote.is_none() && written.is_none() {
            return;
        }
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            tracing::warn!(
                target: "kxed::livecell",
                "Livecell upload cleanup skipped outside a Tokio runtime"
            );
            return;
        };
        let pending = Arc::new(Mutex::new(Some(PendingCleanup {
            runtime: self.runtime.clone(),
            viewer: self.viewer.clone(),
            remote,
            written,
        })));
        // 登记进 plugin task group：Livecell drain 在 transport 关完连接后按剩余窗口 join 它，防止进程退出前慢存储上的删除被 Tokio runtime 丢弃；名额随 future 存活到删除结束。
        let tracked = pending.clone();
        let cleanups = self.tasks.cleanups.clone();
        let admitted = cleanups.try_acquire_owned().is_ok_and(|permit| {
            let work = async move {
                let _permit = permit;
                let taken = tracked.lock().expect("Livecell upload cleanup").take();
                if let Some(cleanup) = taken {
                    cleanup.run().await;
                }
                Ok(())
            };
            self.tasks
                .tasks
                .spawn("livecell-upload-cleanup", work)
                .is_ok()
        });
        if !admitted {
            // cleanup 名额用尽、task group 已停止接纳或满额：future 未被 poll，清理数据仍在槽位里。
            if let Some(cleanup) = pending.lock().expect("Livecell upload cleanup").take() {
                self.runtime.record_upload_cleanup_fallback();
                handle.spawn(cleanup.run());
            }
        }
    }
}

struct PendingCleanup {
    runtime: LivecellRuntime,
    viewer: Viewer,
    remote: Option<(Arc<LivecellForward>, OwnerId, String)>,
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
        if let Some((forward, node, nonce)) = remote {
            release_remote(&forward, node, nonce, &viewer).await;
        }
        if let Some(file) = written {
            // 结局计入 runtime stats，失败由 engine 按窗口合并告警。
            let _ = crate::livecell::as_viewer(
                &runtime,
                &viewer,
                runtime.upload_discard(file, &viewer),
            )
            .await;
        }
    }
}

async fn release_remote(forward: &LivecellForward, node: OwnerId, nonce: String, viewer: &Viewer) {
    let Ok(payload) = serde_json::to_vec(&LcUploadRelease { nonce }) else {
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
