use bytes::Bytes;
use kxed_runtime::capped_bytes::CappedBytes;
use kxed_runtime::fabric::Reject;
#[cfg(test)]
use kxed_utils::codec::LengthCounter;

/// 框架信封用 postcard：形状由框架自己掌握，不需要自描述。
#[doc(hidden)]
pub fn postcard_bytes_prefixed<T>(value: &T, prefix: &[u8]) -> std::result::Result<Bytes, Reject>
where
    T: serde::Serialize + ?Sized,
{
    let buffer = CappedBytes::with_prefix(prefix, kxed_runtime::fabric::MAX_PAYLOAD)
        .ok_or(Reject::TooLarge)?;
    postcard::serialize_with_flavor::<T, _, Bytes>(value, buffer).map_err(|error| match error {
        postcard::Error::SerializeBufferFull => Reject::TooLarge,
        _ => Reject::Encode,
    })
}

/// 业务载荷的编码失败：超出上限是调用方可预期的容量结局，`Invalid` 是类型本身不能编码，带上编码器原文供日志使用。
pub(crate) enum PayloadError {
    TooLarge,
    Invalid(String),
}

/// 业务载荷编码为带字段名的自描述 CBOR，配合 `#[serde(default)]` 支持跨版本字段演进。
pub(crate) fn payload_encode<T>(value: &T, limit: usize) -> std::result::Result<Bytes, PayloadError>
where
    T: serde::Serialize + ?Sized,
{
    payload_encode_reusing(value, Vec::with_capacity(limit.min(256)), limit).map(Bytes::from)
}

/// 编码进调用方交来的缓冲区，沿用它的容量；上限与错误和 `payload_encode` 相同。
pub(crate) fn payload_encode_reusing<T>(
    value: &T,
    buffer: Vec<u8>,
    limit: usize,
) -> std::result::Result<Vec<u8>, PayloadError>
where
    T: serde::Serialize + ?Sized,
{
    use kxed_core::__private::{encode_cbor_into, EncodeFailure};
    encode_cbor_into(value, buffer, limit).map_err(|failure| match failure {
        EncodeFailure::TooLarge => PayloadError::TooLarge,
        EncodeFailure::Invalid(error) => PayloadError::Invalid(error),
    })
}

/// 只计长度、不保留字节：提交前的容量判定之后还要正式编码一次，判定本身不必分配与拷贝。
#[cfg(test)]
pub(crate) fn payload_fits<T>(value: &T, limit: usize) -> bool
where
    T: serde::Serialize + ?Sized,
{
    let mut counter = LengthCounter::new(limit);
    ciborium::ser::into_writer(value, &mut counter).is_ok()
}

#[cfg(test)]
mod tests {
    /// 容量判定与正式编码在同一上限处给出同一结论，判定放行的载荷正式编码不会超限。
    #[test]
    fn the_length_check_agrees_with_the_encoder_at_the_limit() {
        let value = ("subscriber", vec![7u8; 40]);
        let exact = super::payload_encode(&value, usize::MAX)
            .ok()
            .unwrap()
            .len();
        for limit in [exact - 1, exact, exact + 1] {
            let encoded = super::payload_encode(&value, limit).is_ok();
            assert_eq!(super::payload_fits(&value, limit), encoded, "{limit}");
        }
        assert!(super::payload_fits(&value, exact));
        assert!(!super::payload_fits(&value, exact - 1));
    }
}
