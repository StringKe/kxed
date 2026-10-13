//! `kxed::testing::TestApp` 的提交记录：准入成功后把 Task 名与已编码的输入交给本进程装上的记录器。

use crate::TaskId;
use bytes::Bytes;
use serde::de::DeserializeOwned;
use std::sync::{Arc, Mutex, PoisonError, RwLock};

/// 收到准入成功的 Task 名（`TaskSpec::NAME`）与 CBOR 编码的输入。
pub type SubmissionRecorder = Arc<dyn Fn(&'static str, &Bytes) + Send + Sync>;

static RECORDER: RwLock<Option<SubmissionRecorder>> = RwLock::new(None);

/// `.within(..)` 的提交写在调用方事务里，本进程看不到提交还是回滚：先挂在这里，领取到这条记录说明事务已提交。
static WITHIN: Mutex<Vec<(TaskId, &'static str, Bytes)>> = Mutex::new(Vec::new());

/// 装上本进程的记录器，`None` 卸下；同一时刻只有一个，后装的替换先装的。
pub fn record_submissions(recorder: Option<SubmissionRecorder>) {
    *RECORDER.write().unwrap_or_else(PoisonError::into_inner) = recorder;
    within().clear();
}

/// 把记录到的输入按 Task 的编码规则解回 `T`，形状不符时返回 `None`。
pub fn decode_input<T: DeserializeOwned>(payload: &[u8]) -> Option<T> {
    crate::codec::decode_payload(payload).ok()
}

pub(crate) fn submitted(name: &'static str, payload: &Bytes) {
    if let Some(recorder) = recorder() {
        recorder(name, payload);
    }
}

#[cfg(feature = "storage-sql")]
pub(crate) fn submitted_within(id: TaskId, name: &'static str, payload: &Bytes) {
    if recorder().is_some() {
        within().push((id, name, payload.clone()));
    }
}

/// 回滚的提交永远领取不到，留在挂起表里直到下一次装卸记录器。
pub(crate) fn claimed(id: TaskId) {
    let committed = {
        let mut entries = within();
        let index = entries.iter().position(|(pending, ..)| *pending == id);
        index.map(|index| entries.swap_remove(index))
    };
    if let Some((_, name, payload)) = committed {
        submitted(name, &payload);
    }
}

fn recorder() -> Option<SubmissionRecorder> {
    RECORDER
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

fn within() -> std::sync::MutexGuard<'static, Vec<(TaskId, &'static str, Bytes)>> {
    WITHIN.lock().unwrap_or_else(PoisonError::into_inner)
}
