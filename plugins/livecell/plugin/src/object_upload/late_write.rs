//! 写入与复制超时后浏览器得到 503，但请求已发给存储，存储恢复后照样会落盘，留下没有 token 指向的对象。
//! 这里接管仍在途的原请求：等到它有结局或等满上限（停机时至多再等一个上传超时），再按 key 删除一次。

use kxed_core::plugin::{PluginStopToken, PluginTasks};
use object_store::path::Path;
use object_store::{ObjectStore, ObjectStoreExt};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;

/// object_store 客户端自带单次请求期限与数分钟的重试窗口，原请求的结局可能远晚于上传超时。
const WAIT_FACTOR: u32 = 10;
/// 不经 plugin 构造时的名额，与 `max_in_flight_uploads` 的缺省值相同。
const DEFAULT_PERMITS: usize = 128;

pub(crate) type PendingWrite = Pin<Box<dyn Future<Output = object_store::Result<()>> + Send>>;

/// 接管的写入仍持有文件字节，名额限住它们的数量；plugin 装配时登记进 task group，停机时随 drain 收尾。
#[derive(Clone)]
pub(crate) struct LateWrites {
    tasks: Option<PluginTasks>,
    permits: Arc<Semaphore>,
}

impl Default for LateWrites {
    fn default() -> Self {
        Self {
            tasks: None,
            permits: Arc::new(Semaphore::new(DEFAULT_PERMITS)),
        }
    }
}

impl LateWrites {
    pub(crate) fn tracked(tasks: PluginTasks, permits: usize) -> Self {
        Self {
            tasks: Some(tasks),
            permits: Arc::new(Semaphore::new(permits)),
        }
    }

    /// 名额用尽或 task group 已停止接纳时原请求随即放弃，迟到的对象交给应用的存储回收策略。
    pub(crate) fn adopt(
        &self,
        store: Arc<dyn ObjectStore>,
        path: Path,
        write: PendingWrite,
        timeout: Duration,
    ) {
        let Ok(permit) = self.permits.clone().try_acquire_owned() else {
            abandoned(&path, "too many timed-out writes are already being settled");
            return;
        };
        let stop = self.tasks.as_ref().map(PluginTasks::stop_token);
        let key = path.clone();
        let work = async move {
            let _permit = permit;
            settle(store, path, write, timeout, stop).await;
            Ok(())
        };
        match &self.tasks {
            Some(tasks) => {
                if tasks.spawn("livecell-upload-late-write", work).is_err() {
                    abandoned(&key, "the plugin task group no longer accepts tasks");
                }
            }
            None => drop(tokio::spawn(work)),
        }
    }
}

async fn settle(
    store: Arc<dyn ObjectStore>,
    path: Path,
    mut write: PendingWrite,
    timeout: Duration,
    stop: Option<PluginStopToken>,
) {
    let stopped = async {
        match &stop {
            Some(stop) => stop.cancelled().await,
            None => std::future::pending().await,
        }
    };
    let waited = tokio::select! {
        outcome = tokio::time::timeout(timeout.saturating_mul(WAIT_FACTOR), &mut write) => Some(outcome),
        () = stopped => None,
    };
    // 停机时再给原请求一个上传超时：存储刚恢复时它往往马上落盘，先删再落盘就留下了对象。
    let outcome = match waited {
        Some(outcome) => outcome,
        None => tokio::time::timeout(timeout, write).await,
    };
    let landed = matches!(outcome, Ok(Ok(())));
    match tokio::time::timeout(timeout, store.delete(&path)).await {
        Ok(Ok(()) | Err(object_store::Error::NotFound { .. })) if landed => {
            tracing::info!(target: "kxed::livecell", key = %path, "livecell: removed an upload write that reached the object store after its request timed out");
        }
        Ok(Ok(()) | Err(object_store::Error::NotFound { .. })) => {}
        Ok(Err(error)) => {
            tracing::warn!(target: "kxed::livecell", key = %path, error = %error, "livecell: removing a timed-out upload write failed; the object is left to storage reclamation");
        }
        Err(_) => {
            tracing::warn!(target: "kxed::livecell", key = %path, "livecell: removing a timed-out upload write timed out; the object is left to storage reclamation");
        }
    }
}

fn abandoned(path: &Path, reason: &str) {
    tracing::warn!(target: "kxed::livecell", key = %path, reason, "livecell: a timed-out upload write is not settled; a late object is left to storage reclamation");
}
