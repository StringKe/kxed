#[test]
fn malformed_client_frame_is_a_decode_error() {
    assert!(ClientFrame::decode(b"not-postcard").is_err());
}

#[test]
fn client_frame_with_trailing_bytes_is_a_decode_error() {
    let encoded = ClientFrame::Bytes(Bytes::from_static(b"hello"))
        .encode()
        .unwrap();
    assert!(ClientFrame::decode(&encoded).is_ok());
    assert!(ClientFrame::decode(&[encoded.as_ref(), &[0]].concat()).is_err());
}

#[test]
fn event_json_encode_failure_is_a_local_encode_rejection() {
    assert_eq!(
        crate::presence::FrameJsonError::Encode.reject(),
        Reject::Encode
    );
    assert_eq!(
        crate::presence::FrameDeliveryError::EventJson(crate::presence::FrameJsonError::Encode)
            .reject(),
        Reject::Encode
    );
}

#[test]
fn full_connection_outbound_reports_busy() {
    let connections = ConnMap::new();
    let uid = Uid(Bytes::from_static(b"busy"));
    let (sender, _receiver) = mpsc::channel(1);
    connections.bind_with_limit(uid.clone(), connections.alloc(), sender, MAX_PAYLOAD);
    connections
        .send_all(&uid, ClientFrame::Bytes(Bytes::from_static(&[1])))
        .expect("first frame");
    assert_eq!(
        connections.send_all(&uid, ClientFrame::Bytes(Bytes::from_static(&[2]))),
        Err(Reject::Busy)
    );
}

#[test]
fn per_connection_payload_limit_only_skips_the_connection_that_cannot_hold_the_frame() {
    let connections = ConnMap::new();
    let uid = Uid(Bytes::from_static(b"mixed-transports"));
    let (small_sender, mut small_receiver) = mpsc::channel(1);
    let (large_sender, mut large_receiver) = mpsc::channel(1);
    connections.bind_with_limit(uid.clone(), connections.alloc(), small_sender, 5);
    connections.bind_with_limit(uid.clone(), connections.alloc(), large_sender, 10);

    let frame = ClientFrame::Bytes(Bytes::from(vec![0; 6]));
    assert_eq!(
        connections.send_all(&uid, frame.clone()),
        Err(Reject::TooLarge)
    );
    assert_eq!(connections.wire_drop_total(), 1);
    assert!(small_receiver.try_recv().is_err());
    assert_eq!(large_receiver.try_recv().unwrap(), frame);
}

#[test]
fn each_wire_is_validated_once_before_connection_fanout() {
    static BINARY_CALLS: AtomicU64 = AtomicU64::new(0);
    static WEBSOCKET_CALLS: AtomicU64 = AtomicU64::new(0);

    fn binary(frame: &ClientFrame) -> Result<usize, FrameDeliveryError> {
        BINARY_CALLS.fetch_add(1, Ordering::Relaxed);
        Ok(frame.encode().expect("binary frame").len())
    }

    fn websocket(_frame: &ClientFrame) -> Result<usize, FrameDeliveryError> {
        WEBSOCKET_CALLS.fetch_add(1, Ordering::Relaxed);
        Ok(17)
    }

    let connections = ConnMap::new();
    let uid = Uid(Bytes::from_static(b"wire-validation"));
    let frame = ClientFrame::Bytes(Bytes::from_static(b"frame"));
    let mut receivers = Vec::new();
    for validator in [
        FrameValidator::binary(binary),
        FrameValidator::binary(binary),
        FrameValidator::websocket(websocket),
        FrameValidator::websocket(websocket),
    ] {
        let (sender, receiver) = mpsc::channel(1);
        connections.bind_with_validation(
            uid.clone(),
            connections.alloc(),
            sender,
            MAX_PAYLOAD,
            validator,
        );
        receivers.push(receiver);
    }

    BINARY_CALLS.store(0, Ordering::Relaxed);
    WEBSOCKET_CALLS.store(0, Ordering::Relaxed);
    connections.send_all(&uid, frame).expect("fanout");
    assert_eq!(BINARY_CALLS.load(Ordering::Relaxed), 1);
    assert_eq!(WEBSOCKET_CALLS.load(Ordering::Relaxed), 1);
    assert!(
        receivers
            .iter_mut()
            .all(|receiver| receiver.try_recv().is_ok())
    );
}

struct RetainingSink {
    reserved: Arc<AtomicU64>,
}

impl FrameSink for RetainingSink {
    fn try_send(&self, frame: ClientFrame, _wire_bytes: usize) -> Result<(), FrameSendError> {
        let reserved = self.reserved.clone();
        frame.retain_shared_bytes(|bytes| {
            reserved.fetch_add(bytes as u64, Ordering::Relaxed);
            Ok(None)
        })?;
        Ok(())
    }

    fn is_closed(&self) -> bool {
        false
    }
}

#[test]
fn the_shared_frame_reservation_covers_websocket_json_whatever_the_bind_order_is() {
    const BODY: usize = 32;

    fn binary(frame: &ClientFrame) -> Result<usize, FrameDeliveryError> {
        Ok(frame.encode().expect("binary frame").len())
    }

    fn websocket(frame: &ClientFrame) -> Result<usize, FrameDeliveryError> {
        let json =
            frame.websocket_bytes(|_codec, body| Ok(Bytes::from(vec![b'j'; body.len() * 4])))?;
        Ok(json.len())
    }

    for websocket_first in [true, false] {
        let connections = ConnMap::new();
        let uid = Uid(Bytes::from_static(b"mixed-wire-budget"));
        let reserved = Arc::new(AtomicU64::new(0));
        let mut validators = [
            FrameValidator::websocket(websocket),
            FrameValidator::binary(binary),
        ];
        if !websocket_first {
            validators.reverse();
        }
        for validator in validators {
            connections.bind_with_validation(
                uid.clone(),
                connections.alloc(),
                RetainingSink {
                    reserved: reserved.clone(),
                },
                MAX_PAYLOAD,
                validator,
            );
        }

        let frame = ClientFrame::event([0; 16], Bytes::from(vec![0; BODY]));
        connections.send_all(&uid, frame).expect("fanout");
        // 共享租约只领一次，但必须覆盖 body 与 WebSocket JSON 的全部字节。
        assert_eq!(reserved.load(Ordering::Relaxed), (BODY + BODY * 4) as u64);
    }
}

use super::*;
