//! `kxed::testing::TestApp` 的提交记录：准入成功后把 Task 名与已编码的输入交给本进程装上的记录器。

use bytes::Bytes;
use serde::de::DeserializeOwned;
use std::sync::{Arc, PoisonError, RwLock};

/// 收到准入成功的 Task 名（`TaskSpec::NAME`）与 CBOR 编码的输入。
pub type SubmissionRecorder = Arc<dyn Fn(&'static str, &Bytes) + Send + Sync>;

static RECORDER: RwLock<Option<SubmissionRecorder>> = RwLock::new(None);

/// 装上本进程的记录器，`None` 卸下；同一时刻只有一个，后装的替换先装的。
pub fn record_submissions(recorder: Option<SubmissionRecorder>) {
    *RECORDER.write().unwrap_or_else(PoisonError::into_inner) = recorder;
}

/// 把记录到的输入按 Task 的编码规则解回 `T`，形状不符时返回 `None`。
pub fn decode_input<T: DeserializeOwned>(payload: &[u8]) -> Option<T> {
    crate::codec::decode_payload(payload).ok()
}

pub(crate) fn submitted(name: &'static str, payload: &Bytes) {
    let recorder = RECORDER
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    if let Some(recorder) = recorder {
        recorder(name, payload);
    }
}
