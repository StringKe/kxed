use crate::task::MAX_REMOTE_ENCODED_BYTES;
use crate::task::codec::{decode_bounded, encode_bounded};
use crate::task::storage::TaskStoreError;
use crate::task::{
    TaskControlAdapter, TaskControlError, TaskControlOperation, TaskId, TaskOwnerTag,
};
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;

/// `KIND_TASK_PROGRESS` 的请求：进度已按这次 attempt 的模式编码，持久模式下 `encrypted` 声明是密文。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct ProgressRequest {
    pub task_id: TaskId,
    pub attempt: u32,
    pub progress: Bytes,
}

/// 持有 attempt 的进程写入进度的结论；`NotFound` 表示这次 attempt 已在那里收尾。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum ProgressReply {
    Saved,
    TooLarge,
    LeaseLost,
    Unavailable,
    NotFound,
}

impl ProgressReply {
    pub(crate) fn of(result: Result<(), TaskControlError>) -> Self {
        match result {
            Ok(()) => Self::Saved,
            Err(TaskControlError::TooLarge { .. }) => Self::TooLarge,
            Err(TaskControlError::LeaseLost) => Self::LeaseLost,
            Err(_) => Self::Unavailable,
        }
    }
}

/// 转发执行的检查点出口：进度经控制面送回持有 attempt 的进程，由它写进记录或留在内存。
pub(crate) struct Forwarding {
    pub adapter: Arc<dyn TaskControlAdapter>,
    pub coordinator: TaskOwnerTag,
    pub timeout: Duration,
    /// 持有方是持久模式：进度要像本机写入一样先按声明加密。
    pub durable: bool,
}

impl Forwarding {
    pub(super) async fn send(
        &self,
        task_id: TaskId,
        attempt: u32,
        progress: Bytes,
        limit: usize,
    ) -> Result<(), TaskControlError> {
        let request = ProgressRequest {
            task_id,
            attempt,
            progress,
        };
        let wire = encode_bounded(&request, MAX_REMOTE_ENCODED_BYTES)
            .map_err(|_| TaskControlError::TooLarge { limit })?;
        let operation = TaskControlOperation::Progress;
        let reply = self
            .adapter
            .send_to(self.coordinator, operation, wire, self.timeout)
            .await
            .map_err(|_| TaskControlError::OwnerUnavailable)?;
        match decode_bounded::<ProgressReply>(&reply) {
            Ok(ProgressReply::Saved) => Ok(()),
            Ok(ProgressReply::TooLarge) => Err(TaskControlError::TooLarge { limit }),
            Ok(ProgressReply::LeaseLost | ProgressReply::NotFound) => {
                Err(TaskControlError::LeaseLost)
            }
            Ok(ProgressReply::Unavailable) => {
                Err(TaskControlError::Storage(TaskStoreError::Unavailable))
            }
            Err(_) => Err(TaskControlError::OwnerUnavailable),
        }
    }
}

#[cfg(test)]
mod golden {
    //! 进度回送帧的 postcard 字节。`task` 模块不依赖 Fabric，这里不读 `HELLO_VERSION`；字节变化说明混版本节点会互相解错，必须抬升 `crate::fabric::HELLO_VERSION` 并更新这里的字节。
    use super::{ProgressReply, ProgressRequest};
    use crate::task::TaskId;
    use bytes::Bytes;

    fn hex(value: &impl serde::Serialize) -> String {
        let bytes = postcard::to_allocvec(value).expect("sample encodes");
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    #[test]
    fn progress_frames_are_pinned() {
        let request = ProgressRequest {
            task_id: TaskId::from_bytes([5; 16]),
            attempt: 2,
            progress: Bytes::from_static(b"p"),
        };
        let pinned = concat!("05050505050505050505050505050505", "02", "0170");
        assert_eq!(
            hex(&request),
            pinned,
            "ProgressRequest wire bytes changed: bump crate::fabric::HELLO_VERSION, pin the new bytes and record it in CHANGELOG.md"
        );
        let decoded: ProgressRequest =
            crate::task::codec::decode_bounded(&hex_bytes(pinned)).unwrap();
        assert_eq!((decoded.task_id, decoded.attempt), (request.task_id, 2));
        let replies = [
            (ProgressReply::Saved, "00"),
            (ProgressReply::TooLarge, "01"),
            (ProgressReply::LeaseLost, "02"),
            (ProgressReply::Unavailable, "03"),
            (ProgressReply::NotFound, "04"),
        ];
        for (reply, bytes) in replies {
            assert_eq!(
                hex(&reply),
                bytes,
                "{reply:?} wire bytes changed: bump crate::fabric::HELLO_VERSION and pin the new bytes"
            );
            assert_eq!(
                crate::task::codec::decode_bounded::<ProgressReply>(&hex_bytes(bytes)).unwrap(),
                reply
            );
        }
    }

    fn hex_bytes(text: &str) -> Vec<u8> {
        let pair =
            |chunk: &[u8]| u8::from_str_radix(std::str::from_utf8(chunk).unwrap(), 16).unwrap();
        text.as_bytes().chunks(2).map(pair).collect()
    }
}
