use super::*;

#[test]
fn every_reject_reason_round_trips_with_local_only_reasons_closed() {
    use crate::fabric::types::Reject;

    for (reason, expected) in [
        (Reject::Busy, Reject::Busy),
        (Reject::Closed, Reject::Closed),
        (Reject::NoRoute, Reject::NoRoute),
        (Reject::TooLarge, Reject::TooLarge),
        (Reject::PeerDead, Reject::Closed),
        (Reject::Encode, Reject::Closed),
    ] {
        for ask in [false, true] {
            let frame = Frame::Reject { id: 7, ask, reason };
            for bytes in [
                encode(&frame),
                super::super::encode_wire(frame).segment(0).clone(),
            ] {
                match decode(&bytes).unwrap() {
                    Frame::Reject {
                        id,
                        ask: actual_ask,
                        reason: actual,
                    } => {
                        assert_eq!((id, actual_ask, actual), (7, ask, expected));
                    }
                    other => panic!("not reject: {other:?}"),
                }
            }
        }
    }
}

#[test]
fn credit_frames_round_trip_their_amount() {
    match decode(&encode(&Frame::Credit(256))).unwrap() {
        Frame::Credit(n) => assert_eq!(n, 256),
        _ => panic!("not credit"),
    }
}

#[test]
fn cancel_ask_requires_a_nonzero_correlation_and_empty_control_body() {
    let bytes = encode(&Frame::CancelAsk { corr: 9 });
    assert!(matches!(
        decode(&bytes).unwrap(),
        Frame::CancelAsk { corr: 9 }
    ));

    let mut zero = BytesMut::from(&bytes[4..]);
    zero[20..36].fill(0);
    assert!(matches!(
        decode_rest(zero.freeze()),
        Err(CodecError::BadControl)
    ));

    let mut payload = BytesMut::from(&bytes[4..]);
    payload.extend_from_slice(b"x");
    assert!(matches!(
        decode_rest(payload.freeze()),
        Err(CodecError::BadControl)
    ));
}

#[test]
fn rejects_reserved_byte_and_unknown_flag_bits() {
    let frame = encode(&Frame::Credit(1));
    let mut reserved = BytesMut::from(&frame[4..]);
    reserved[1] = 1;
    assert_eq!(
        decode_rest(reserved.freeze()).unwrap_err(),
        CodecError::BadFlags
    );

    let mut flags = BytesMut::from(&frame[4..]);
    flags[0] |= 0x80;
    assert_eq!(
        decode_rest(flags.freeze()).unwrap_err(),
        CodecError::BadFlags
    );
}

#[test]
fn rejects_non_exact_control_payloads_and_headers() {
    let frame = encode(&Frame::Credit(1));
    let mut too_long = BytesMut::from(&frame[4..]);
    too_long.extend_from_slice(&[0]);
    assert_eq!(
        decode_rest(too_long.freeze()).unwrap_err(),
        CodecError::BadControl
    );

    let mut nonempty_dest = BytesMut::from(&frame[4..]);
    // dest_len 是 40-byte 固定 header 中最后一个 u16。
    nonempty_dest[38] = 1;
    assert_eq!(
        decode_rest(nonempty_dest.freeze()).unwrap_err(),
        CodecError::BadControl
    );

    let zero = encode(&Frame::Credit(0));
    assert_eq!(decode(&zero).unwrap_err(), CodecError::BadControl);
}

#[test]
fn ack_batch_length_is_exact() {
    let frame = encode_ack_batch(&[1, 2]);
    let mut truncated = BytesMut::from(&frame[4..]);
    truncated.truncate(truncated.len() - 1);
    assert_eq!(
        decode_rest(truncated.freeze()).unwrap_err(),
        CodecError::BadControl
    );
}

#[test]
fn too_large_reply_status_has_no_payload() {
    let frame = encode(&Frame::ReplyTooLarge { corr: 9 });
    assert!(matches!(
        decode(&frame).unwrap(),
        Frame::ReplyTooLarge { corr: 9 }
    ));
    let mut invalid = BytesMut::from(&frame[4..]);
    invalid.extend_from_slice(b"x");
    assert_eq!(
        decode_rest(invalid.freeze()).unwrap_err(),
        CodecError::BadControl
    );
}

#[test]
fn departing_control_frame_round_trips_and_rejects_extra_fields() {
    let frame = encode(&Frame::Departing);
    assert!(matches!(decode(&frame).unwrap(), Frame::Departing));
    let mut extra = BytesMut::from(&frame[4..]);
    extra.extend_from_slice(b"x");
    let mut kind = BytesMut::from(&frame[4..]);
    kind[2] = 1;
    for invalid in [extra, kind] {
        assert_eq!(
            decode_rest(invalid.freeze()).unwrap_err(),
            CodecError::BadControl
        );
    }
}
