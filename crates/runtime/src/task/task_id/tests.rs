use super::*;
use crate::task::{CronOccurrenceId, CronScheduleId};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::fmt::{Debug, Display};

#[test]
fn task_id_round_trips_without_exposing_runtime_identity() {
    let id = TaskId::from_bytes([0x5a; 16]);
    let rendered = id.to_string();
    assert_eq!(rendered.len(), 32);
    assert_eq!(rendered.parse(), Ok(id));
    assert!("5a".parse::<TaskId>().is_err());
    assert!(
        "zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz"
            .parse::<TaskId>()
            .is_err()
    );
}

fn cbor<T: Serialize>(value: &T) -> Vec<u8> {
    let mut encoded = Vec::new();
    ciborium::into_writer(value, &mut encoded).unwrap();
    encoded
}

/// 二进制格式逐字节等于写死的 derive 形态并能解回；JSON 是 `Display` 的文本并能解回。
fn assert_forms<T>(id: T, postcard_bytes: &[u8], cbor_bytes: &[u8])
where
    T: Serialize + DeserializeOwned + Display + PartialEq + Debug,
{
    assert_eq!(postcard::to_stdvec(&id).unwrap(), postcard_bytes);
    assert_eq!(postcard::from_bytes::<T>(postcard_bytes).unwrap(), id);
    assert_eq!(cbor(&id), cbor_bytes);
    assert_eq!(ciborium::from_reader::<T, _>(cbor_bytes).unwrap(), id);
    let json = serde_json::to_string(&id).unwrap();
    assert_eq!(json, format!("\"{id}\""));
    assert_eq!(serde_json::from_str::<T>(&json).unwrap(), id);
}

#[test]
fn hex_ids_are_text_in_json_and_keep_their_binary_bytes() {
    let mut cbor_array = vec![0x90];
    for _ in 0..16 {
        cbor_array.extend([0x18, 0x5a]);
    }
    assert_forms(TaskId::from_bytes([0x5a; 16]), &[0x5a; 16], &cbor_array);
    assert_forms(
        CronScheduleId::from_bytes([0x5a; 16]),
        &[0x5a; 16],
        &cbor_array,
    );
}

#[test]
fn occurrence_ids_are_text_in_json_and_keep_their_binary_bytes() {
    let id = CronOccurrenceId::new(CronScheduleId::from_bytes([0x01; 16]), 5);
    let mut postcard_bytes = vec![0x01; 16];
    postcard_bytes.extend([0x0a, 0x00]);
    let mut cbor_bytes = vec![0xa3, 0x6b];
    cbor_bytes.extend(b"schedule_id");
    cbor_bytes.push(0x90);
    cbor_bytes.extend([0x01; 16]);
    cbor_bytes.push(0x71);
    cbor_bytes.extend(b"scheduled_unix_ms");
    cbor_bytes.extend([0x05, 0x68]);
    cbor_bytes.extend(b"sequence");
    cbor_bytes.push(0x00);
    assert_forms(id, &postcard_bytes, &cbor_bytes);
}

#[test]
fn malformed_text_ids_are_rejected_by_human_readable_formats() {
    assert!(serde_json::from_str::<TaskId>("\"5a\"").is_err());
    assert!(serde_json::from_str::<TaskId>("[1,2,3]").is_err());
    assert!(serde_json::from_str::<CronScheduleId>("\"0x00\"").is_err());
    assert!(serde_json::from_str::<CronOccurrenceId>("\"a:b:c\"").is_err());
}
