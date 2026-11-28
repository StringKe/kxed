use super::{CodecError, DEST_NODE, DEST_TOPIC, DEST_USER, FIXED_HEADER_REST, MAX_DEST_LEN};
use crate::fabric::types::{
    Dest, Envelope, EnvelopeParts, NodeId, TopicId, Uid, MAX_METADATA, MAX_PAYLOAD, TRACE_LEN,
};
use bytes::Bytes;

pub(super) fn validate_control_header(
    kind: u16,
    id: u128,
    corr: u128,
    dest_ty: u16,
    dest_len: usize,
    metadata_len: usize,
) -> Result<(), CodecError> {
    if kind != 0
        || id != 0
        || corr != 0
        || dest_ty != DEST_NODE
        || dest_len != 0
        || metadata_len != 0
    {
        return Err(CodecError::BadControl);
    }
    Ok(())
}

pub fn validate_envelope(env: &Envelope) -> Result<(), CodecError> {
    let destination_len = dest_len(&env.dest);
    if destination_len > MAX_DEST_LEN || env.payload.len() > MAX_PAYLOAD {
        return Err(CodecError::TooLarge);
    }
    Ok(())
}

pub fn validate_envelope_parts(parts: &EnvelopeParts) -> Result<(), CodecError> {
    validate_envelope(parts.envelope())?;
    if parts.metadata().len() > MAX_METADATA {
        return Err(CodecError::TooLarge);
    }
    if !parts.metadata().is_empty()
        && (!crate::fabric::types::allows_metadata_kind(parts.kind)
            || !matches!(parts.dest, Dest::Local | Dest::Node(_)))
    {
        return Err(CodecError::BadMetadata);
    }
    Ok(())
}

pub(crate) fn encoded_envelope_len(env: &Envelope) -> usize {
    let trace = if env.trace.is_some() { TRACE_LEN } else { 0 };
    4 + FIXED_HEADER_REST + trace + dest_len(&env.dest) + env.payload.len()
}

pub(crate) fn encoded_envelope_parts_len(parts: &EnvelopeParts) -> usize {
    encoded_envelope_len(parts.envelope()) + parts.metadata().len()
}

pub(super) fn dest_len(dest: &Dest) -> usize {
    match dest {
        Dest::Local | Dest::Node(_) => 16,
        Dest::User(uid) => uid.0.len(),
        Dest::Topic(topic) => topic.0.len(),
    }
}

pub(super) fn decode_dest(ty: u16, key: &Bytes) -> Result<Dest, CodecError> {
    match ty {
        DEST_NODE => {
            if key.is_empty() {
                return Ok(Dest::Node(NodeId(0)));
            }
            if key.len() != 16 {
                return Err(CodecError::BadDest);
            }
            let mut b = [0u8; 16];
            b.copy_from_slice(key);
            Ok(Dest::Node(NodeId(u128::from_le_bytes(b))))
        }
        DEST_USER => Ok(Dest::User(Uid(key.clone()))),
        DEST_TOPIC => Ok(Dest::Topic(TopicId(key.clone()))),
        _ => Err(CodecError::BadDest),
    }
}
