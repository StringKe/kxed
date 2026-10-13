//! `KIND_TASK_SETTLE` 结算唤醒帧（`Notification`）的 postcard 字节。帧类型在 crate 内，不读 `HELLO_VERSION`；
//! 布局依次是 admitted（1 字节 bool）、settled（varint 条数加每个 TaskId 16 字节）、lanes（1 字节位图）。

use super::{Notification, Signals, MAX_NOTIFICATION_BYTES};
use crate::{TaskId, TaskSubmitError};
use futures_util::FutureExt;

const CHANGED: &str = "Task settle notification bytes changed: mixed-version nodes drop each other's wake hints; bump kxed_fabric::HELLO_VERSION, pin the new bytes and add a docs/UPGRADING.md section";

const ADMITTED_LANE_0: &str = "010001";
const SETTLED_AND_GRAPH_LANE: &str = concat!("01", "01", "07070707070707070707070707070707", "02");
const SETTLED_ONLY: &str = concat!("00", "01", "07070707070707070707070707070707", "00");

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    let pair = |chunk: &[u8]| u8::from_str_radix(std::str::from_utf8(chunk).unwrap(), 16).unwrap();
    text.as_bytes().chunks(2).map(pair).collect()
}

fn settled() -> TaskId {
    TaskId::from_bytes([7; 16])
}

#[test]
fn settle_notification_bytes_are_pinned() {
    for (notification, pinned) in [
        (
            Notification {
                admitted: true,
                settled: Vec::new(),
                lanes: 1,
            },
            ADMITTED_LANE_0,
        ),
        (
            Notification {
                admitted: true,
                settled: vec![settled()],
                lanes: 2,
            },
            SETTLED_AND_GRAPH_LANE,
        ),
        (
            Notification {
                admitted: false,
                settled: vec![settled()],
                lanes: 0,
            },
            SETTLED_ONLY,
        ),
    ] {
        let encoded = crate::codec::encode_bounded(&notification, MAX_NOTIFICATION_BYTES).unwrap();
        assert_eq!(hex(&encoded), pinned, "{CHANGED}");
    }
}

#[tokio::test]
async fn pinned_bytes_wake_the_lane_and_readers_they_name() {
    let (signals, _outbound) = Signals::new();
    let mut reader = signals.subscribe(settled());
    signals.receive(&unhex(SETTLED_AND_GRAPH_LANE)).unwrap();
    assert!(reader.changed().now_or_never().is_some());
    assert!(signals.admitted[1].notified().now_or_never().is_some());
    assert!(signals.admitted[0].notified().now_or_never().is_none());

    let (signals, _outbound) = Signals::new();
    signals.receive(&unhex(ADMITTED_LANE_0)).unwrap();
    assert!(signals.admitted[0].notified().now_or_never().is_some());
    assert!(signals.admitted[1].notified().now_or_never().is_none());
}

/// 少了尾部 lanes 位图的帧解不开，按坏帧拒收；唤醒丢失后由 `storage_poll_interval` 轮询发现工作。
#[tokio::test]
async fn a_frame_without_the_lane_bitmap_is_rejected() {
    let (signals, _outbound) = Signals::new();
    let mut reader = signals.subscribe(settled());
    let pinned = unhex(SETTLED_ONLY);
    assert_eq!(
        signals.receive(&pinned[..pinned.len() - 1]),
        Err(TaskSubmitError::Serialization)
    );
    assert!(reader.changed().now_or_never().is_none());
}
