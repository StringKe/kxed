use super::validation::{decode_dest, validate_control_header};
use super::{
    validate_envelope_parts, AckBatch, CodecError, Frame, DEST_NODE, FIXED_HEADER_REST,
    FLAG_ACK_BATCH, FLAG_ASK, FLAG_CANCEL_ASK, FLAG_CREDIT, FLAG_DEPARTING, FLAG_HAS_TRACE,
    FLAG_REJECT, FLAG_REPLY, FLAG_TELL, FLAG_TYPE_MASK, FLAG_WANT_ACK, MAX_FRAME_REST,
};
use crate::fabric::types::{
    Envelope, EnvelopeParts, Reject, ReplyParts, ACK_BATCH_IDS, MAX_METADATA, MAX_PAYLOAD,
    TRACE_LEN,
};
use bytes::{Buf, Bytes};

pub fn decode_rest(mut rest: Bytes) -> Result<Frame, CodecError> {
    if rest.len() < FIXED_HEADER_REST {
        return Err(CodecError::Truncated);
    }
    if rest.len() > MAX_FRAME_REST {
        return Err(CodecError::TooLarge);
    }
    let flags = rest.get_u8();
    let reserved = rest.get_u8();
    let kind = rest.get_u16_le();
    let id = rest.get_u128_le();
    let corr = rest.get_u128_le();
    let dest_ty = rest.get_u16_le();
    let dest_len = rest.get_u16_le() as usize;
    let metadata_len = rest.get_u16_le() as usize;
    if reserved != 0 || flags & !(FLAG_TYPE_MASK | FLAG_WANT_ACK | FLAG_HAS_TRACE) != 0 {
        return Err(CodecError::BadFlags);
    }
    let ty = flags & FLAG_TYPE_MASK;
    let trace = if flags & FLAG_HAS_TRACE == 0 {
        None
    } else if ty != FLAG_TELL && ty != FLAG_ASK {
        return Err(CodecError::BadFlags);
    } else if rest.len() < TRACE_LEN {
        return Err(CodecError::Truncated);
    } else {
        let mut trace = [0; TRACE_LEN];
        rest.copy_to_slice(&mut trace);
        Some(trace)
    };
    if metadata_len > MAX_METADATA
        || rest.len()
            < dest_len
                .checked_add(metadata_len)
                .ok_or(CodecError::TooLarge)?
    {
        return Err(if metadata_len > MAX_METADATA {
            CodecError::TooLarge
        } else {
            CodecError::Truncated
        });
    }
    let dest_key = rest.copy_to_bytes(dest_len);
    let metadata = rest.copy_to_bytes(metadata_len);
    let payload = rest;
    if payload.len() > MAX_PAYLOAD {
        return Err(CodecError::TooLarge);
    }
    if flags & FLAG_WANT_ACK != 0 && ty != FLAG_TELL {
        return Err(CodecError::BadFlags);
    }
    match ty {
        FLAG_REJECT => {
            if dest_ty != DEST_NODE
                || dest_len != 0
                || !metadata.is_empty()
                || !payload.is_empty()
                || (id == 0) == (corr == 0)
            {
                return Err(CodecError::BadControl);
            }
            let reason = match kind {
                0 => Reject::Busy,
                1 => Reject::Closed,
                2 => Reject::NoRoute,
                3 => Reject::TooLarge,
                _ => return Err(CodecError::BadControl),
            };
            Ok(Frame::Reject {
                id: if id == 0 { corr } else { id },
                ask: id == 0,
                reason,
            })
        }
        FLAG_CREDIT => {
            validate_control_header(kind, id, corr, dest_ty, dest_len, metadata_len)?;
            if payload.len() != 4 {
                return Err(CodecError::BadControl);
            }
            let n = u32::from_le_bytes(payload[..4].try_into().unwrap());
            if n == 0 {
                return Err(CodecError::BadControl);
            }
            Ok(Frame::Credit(n))
        }
        FLAG_CANCEL_ASK => {
            if kind != 0
                || id != 0
                || corr == 0
                || dest_ty != DEST_NODE
                || dest_len != 0
                || !metadata.is_empty()
            {
                return Err(CodecError::BadControl);
            }
            if !payload.is_empty() {
                return Err(CodecError::BadControl);
            }
            Ok(Frame::CancelAsk { corr })
        }
        FLAG_DEPARTING => {
            validate_control_header(kind, id, corr, dest_ty, dest_len, metadata_len)?;
            if !payload.is_empty() {
                return Err(CodecError::BadControl);
            }
            Ok(Frame::Departing)
        }
        FLAG_ACK_BATCH => {
            validate_control_header(kind, id, corr, dest_ty, dest_len, metadata_len)?;
            if payload.len() < 2 {
                return Err(CodecError::BadControl);
            }
            let count = u16::from_le_bytes(payload[..2].try_into().unwrap()) as usize;
            if count == 0 || count > ACK_BATCH_IDS || payload.len() != 2 + count * 16 {
                return Err(CodecError::BadControl);
            }
            let mut off = 2;
            for _ in 0..count {
                if off + 16 > payload.len() {
                    return Err(CodecError::BadControl);
                }
                let mut b = [0u8; 16];
                b.copy_from_slice(&payload[off..off + 16]);
                let id = u128::from_le_bytes(b);
                if id == 0 {
                    return Err(CodecError::BadControl);
                }
                off += 16;
            }
            Ok(Frame::AckBatch(AckBatch {
                ids: payload.slice(2..),
            }))
        }
        FLAG_REPLY => {
            if id != 0 || corr == 0 || dest_ty != DEST_NODE || dest_len != 0 || kind > 2 {
                return Err(CodecError::BadControl);
            }
            if kind == 2 {
                if !metadata.is_empty() || !payload.is_empty() {
                    return Err(CodecError::BadControl);
                }
                Ok(Frame::ReplyTooLarge { corr })
            } else {
                let parts =
                    ReplyParts::segmented(metadata, payload).map_err(|_| CodecError::TooLarge)?;
                Ok(Frame::Reply {
                    corr,
                    ok: kind == 0,
                    parts,
                })
            }
        }
        FLAG_TELL | FLAG_ASK => {
            if id == 0 || (dest_ty == DEST_NODE && dest_len != 16) {
                return Err(CodecError::BadControl);
            }
            if ty == FLAG_TELL && corr != 0 && !crate::fabric::types::allows_tell_tag(kind) {
                return Err(CodecError::BadControl);
            }
            if ty == FLAG_ASK && corr == 0 {
                return Err(CodecError::BadControl);
            }
            let dest = decode_dest(dest_ty, &dest_key)?;
            let envelope = Envelope {
                id,
                corr,
                kind,
                dest,
                payload,
                want_ack: flags & FLAG_WANT_ACK != 0,
                trace,
                source: None,
                source_generation: None,
                route_applied: false,
            };
            let env =
                EnvelopeParts::segmented(envelope, metadata).map_err(|error| match error {
                    Reject::TooLarge => CodecError::TooLarge,
                    _ => CodecError::BadMetadata,
                })?;
            validate_envelope_parts(&env)?;
            if ty == FLAG_ASK {
                Ok(Frame::Ask(env))
            } else {
                Ok(Frame::Tell(env))
            }
        }
        _ => Err(CodecError::BadDest),
    }
}
