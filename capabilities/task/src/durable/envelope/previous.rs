use super::{Envelope, ENVELOPE_FORMAT};

/// 前一个信封格式：字段与次序同本格式，只是重试策略不会带 `RetryPolicy::steps` 的退避表，
/// 而没有退避表的策略两种格式写出的字节相同，所以按本格式的结构读出。
pub(crate) const PREVIOUS_ENVELOPE_FORMAT: u8 = 5;

/// 读出后按本格式持有，下一次检查点或结算写回本格式。
pub(super) fn decode(bytes: &[u8]) -> Option<Envelope> {
    let mut envelope: Envelope = crate::codec::decode_bounded(bytes).ok()?;
    if envelope.format != PREVIOUS_ENVELOPE_FORMAT || !envelope.retry.step_table().is_empty() {
        return None;
    }
    envelope.format = ENVELOPE_FORMAT;
    Some(envelope)
}

#[cfg(any(test, feature = "fuzz"))]
pub(super) fn encode(envelope: &Envelope) -> bytes::Bytes {
    let previous = Envelope {
        format: PREVIOUS_ENVELOPE_FORMAT,
        ..envelope.clone()
    };
    crate::codec::encode_bounded(&previous, crate::storage::MAX_STORED_TASK_BYTES)
        .expect("a valid envelope fits the previous format")
}
