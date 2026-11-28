//! `fuzz/` 的入口：对端或存储给出的不可信字节走生产解码路径，违反不变式时 panic 交给 libFuzzer 记录。
//! postcard 接受冗长 varint，同一个值有多种字节形式，所以不变式是「重编码后能解开且编码幂等」。
//! 入口都返回输入是否解码成功，种子测试据此确认每个 target 有合法样本。

mod cron_text;
mod seeds;
#[cfg(test)]
mod tests;

/// 首字节选择 Cron、Graph 或 control；Cron 后面依次为 NUL 分隔的 JSON、输入和审计 JSON。
#[cfg(feature = "task-redis")]
pub fn redis_cron(data: &[u8]) -> bool {
    crate::task::storage::redis_fuzz::decode_cron(data)
}

use crate::task::codec::{decode_bounded, decode_payload, encode_bounded, encode_payload};
use crate::task::context::{ProgressReply, ProgressRequest};
use crate::task::cron::protocol::{CronCancelReply, CronCancelRequest};
use crate::task::durable::cron::template::Template;
use crate::task::durable::envelope::Envelope;
use crate::task::durable::remote;
use crate::task::entry::StoredResult;
use crate::task::runtime::{
    CronAdmitReply, CronAdmitRequest, SeenHandoffReply, SeenHandoffRequest,
};
use crate::task::service::{TaskCancelReply, TaskControlRequest, TaskResultReply, TaskStatusReply};
use crate::task::storage::TaskStoreError;
use serde::de::DeserializeOwned;
use serde::Serialize;

pub use cron_text::cron_and_ids;
pub use seeds::seeds;

fn idempotent<T: Serialize>(value: &T, decode: impl Fn(&[u8]) -> Option<T>) -> bool {
    let first = encode_bounded(value, usize::MAX).expect("a decoded value re-encodes");
    let again = decode(&first).expect("re-encoded bytes decode");
    let second = encode_bounded(&again, usize::MAX).expect("a decoded value re-encodes");
    assert_eq!(first, second, "encoding is not idempotent");
    true
}

fn strict<T: Serialize + DeserializeOwned>(wire: &[u8]) -> bool {
    decode_bounded::<T>(wire)
        .is_ok_and(|value| idempotent(&value, |bytes| decode_bounded(bytes).ok()))
}

/// 业务载荷（Task 输入、结果、业务错误）的 CBOR 解码入口；NaN 不等于自身，所以按重编码字节比较。
pub fn payload(wire: &[u8]) -> bool {
    let Ok(value) = decode_payload::<ciborium::Value>(wire) else {
        return false;
    };
    let first = encode_payload(&value, usize::MAX).expect("a decoded payload re-encodes");
    let again = decode_payload::<ciborium::Value>(&first).expect("re-encoded payload decodes");
    let second = encode_payload(&again, usize::MAX).expect("a decoded payload re-encodes");
    assert_eq!(first, second, "payload encoding is not idempotent");
    true
}

/// `KIND_TASK_EXECUTE` 的请求帧，含带租约的 fenced 帧；重编码一律写当前版本。
pub fn remote_request(wire: &[u8]) -> bool {
    let Ok((request, lease)) = remote::decode(wire) else {
        return false;
    };
    let first = remote::encode(&request, lease).expect("a decoded request re-encodes");
    let (again, again_lease) = remote::decode(&first).expect("re-encoded request decodes");
    assert_eq!(again_lease, lease);
    assert_eq!(remote::encode(&again, again_lease).ok(), Some(first));
    true
}

/// 首字节选类型：Task 控制面、Cron 准入、取消与 handoff 的请求和应答，远端执行应答、进度回送与存储结果。
pub fn control_wire(data: &[u8]) -> bool {
    let Some((selector, wire)) = data.split_first() else {
        return false;
    };
    match selector % 14 {
        0 => strict::<TaskControlRequest>(wire),
        1 => strict::<TaskStatusReply>(wire),
        2 => strict::<TaskResultReply>(wire),
        3 => strict::<TaskCancelReply>(wire),
        4 => strict::<CronCancelRequest>(wire),
        5 => strict::<CronCancelReply>(wire),
        6 => strict::<CronAdmitRequest>(wire),
        7 => strict::<CronAdmitReply>(wire),
        8 => strict::<SeenHandoffRequest>(wire),
        9 => strict::<SeenHandoffReply>(wire),
        10 => strict::<StoredResult>(wire),
        11 => crate::task::decode_remote_reply(wire)
            .is_some_and(|reply| idempotent(&reply, crate::task::decode_remote_reply)),
        12 => strict::<ProgressRequest>(wire),
        _ => strict::<ProgressReply>(wire),
    }
}

/// Redis task hash 三字段模糊测试入口：首字节低两位控制输入与结果存在性，次字节为输入长度，后续依次为输入、元数据 JSON（NUL 分隔）与结果。
#[cfg(feature = "task-redis")]
pub fn redis_meta(data: &[u8]) -> bool {
    let [flags, length, rest @ ..] = data else {
        return false;
    };
    let (input, rest) = rest.split_at(usize::from(*length).min(rest.len()));
    let (metadata, result) = match rest.iter().position(|byte| *byte == 0) {
        Some(end) => (&rest[..end], &rest[end + 1..]),
        None => (rest, &[][..]),
    };
    let input = (flags & 1 == 1).then_some(input);
    let result = (flags & 2 == 2).then_some(result);
    crate::task::storage::redis_fuzz::decode(metadata, input, result)
}

/// 存储里的记录：首字节偶数是 Task 信封，奇数是 Cron 模板。能读出的记录必须能原样写回。
pub fn stored_record(data: &[u8]) -> bool {
    let Some((selector, record)) = data.split_first() else {
        return false;
    };
    if selector % 2 == 0 {
        return match Envelope::decode(record) {
            Ok(envelope) => {
                envelope
                    .options()
                    .expect("a decoded envelope has valid options");
                let first = envelope.encode().expect("a decoded envelope re-encodes");
                let again = Envelope::decode(&first).expect("re-encoded envelope decodes");
                assert_eq!(again.encode().ok(), Some(first));
                true
            }
            Err(error) => {
                assert_eq!(error, TaskStoreError::CorruptRecord);
                false
            }
        };
    }
    match Template::decode(record) {
        Ok(template) => {
            template
                .options()
                .expect("a decoded template has valid options");
            let first = template.encode().expect("a decoded template re-encodes");
            let again = Template::decode(&first).expect("re-encoded template decodes");
            assert_eq!(again.encode().ok(), Some(first));
            assert!(again.is_same_plan(&template));
            let _ = template.id("fuzz.task", 1);
            let _ = template.legacy_encoding();
            let _ = template.next_after(0);
            true
        }
        Err(error) => {
            assert_eq!(error, TaskStoreError::CorruptRecord);
            false
        }
    }
}
