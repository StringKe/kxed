#[test]
fn malformed_client_frame_is_a_decode_error() {
    assert!(ClientFrame::decode(b"not-postcard").is_err());
}

#[test]
fn full_connection_outbound_reports_busy() {
    let connections = ConnMap::new();
    let uid = Uid(Bytes::from_static(b"busy"));
    let (sender, _receiver) = mpsc::channel(1);
    connections.bind(uid.clone(), connections.alloc(), sender);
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
    assert_eq!(connections.wire_drops(), 1);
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
    assert!(receivers
        .iter_mut()
        .all(|receiver| receiver.try_recv().is_ok()));
}
use super::*;
