use crate::resident::error::ResidentCallError;
use crate::resident::payload;
use crate::resident::wire::{self, ResidentCallReply, WireError};
use crate::resident::Resident;
use bytes::Bytes;

pub(super) fn encode_business_reply<R: Resident>(
    reply: &R::Reply,
    reply_limit: u32,
) -> ResidentCallReply {
    let limit = (reply_limit as usize).min(R::MAX_ENCODED_REPLY_BYTES);
    wire::encode_bounded(reply, limit)
        .map_or(ResidentCallReply::ReplyUndeliverable, ResidentCallReply::Ok)
}

pub(super) fn map_call_error<R: Resident>(error: ResidentCallError<R::Error>) -> ResidentCallReply {
    match error {
        ResidentCallError::Business(business) => encode_error_bytes::<R>(&business).map_or(
            ResidentCallReply::ReplyUndeliverable,
            ResidentCallReply::Business,
        ),
        ResidentCallError::Activate(business) => encode_error_bytes::<R>(&business)
            .map_or_else(wire_error_reply, ResidentCallReply::ActivateFailed),
        ResidentCallError::Busy => ResidentCallReply::Busy,
        ResidentCallError::Superseded => ResidentCallReply::Superseded,
        ResidentCallError::TooLarge => ResidentCallReply::TooLarge,
        ResidentCallError::Codec => ResidentCallReply::Codec,
        ResidentCallError::ReplyUndeliverable => ResidentCallReply::ReplyUndeliverable,
        ResidentCallError::Panic => ResidentCallReply::Panic,
        // 超时有专属变体：`Busy` 的合同是「没执行过，可安全重试」，而超时的 handler 可能已经把副作用做了一半，两者不能合并。
        ResidentCallError::Timeout => ResidentCallReply::Timeout,
        // actor 在 handler 执行中被 abort：可能已执行，不能折成可重试的 `Busy`。
        // wire 上与超时共用「可能已执行、不重试」的 `Timeout`。
        ResidentCallError::Interrupted => ResidentCallReply::Timeout,
        ResidentCallError::Unavailable | ResidentCallError::Closed => ResidentCallReply::NotOwner,
        ResidentCallError::NotRegistered => ResidentCallReply::NotRegistered,
        // 本机 service 不会给已解出的 id 产出这个结局，按 handler 未执行的解码失败回复。
        ResidentCallError::InvalidId(_) => ResidentCallReply::Codec,
    }
}

fn encode_error_bytes<R: Resident>(error: &R::Error) -> Result<Bytes, WireError> {
    payload::encode(error, R::MAX_ENCODED_REPLY_BYTES)
}

/// 只用于 handler 未执行的 `activate` 错误；handler 执行后的编码失败一律是 `ReplyUndeliverable`。
fn wire_error_reply(error: WireError) -> ResidentCallReply {
    match error {
        WireError::TooLarge => ResidentCallReply::TooLarge,
        WireError::Codec => ResidentCallReply::Codec,
    }
}
