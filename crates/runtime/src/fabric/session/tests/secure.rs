use super::*;

fn tell(id: u128) -> Bytes {
    encode(&Frame::Tell(
        EnvelopeParts::plain(Envelope {
            id,
            corr: 0,
            kind: 40,
            dest: crate::fabric::types::Dest::Node(NodeId(2)),
            payload: Bytes::from_static(b"payload"),
            want_ack: false,
            source: None,
            source_generation: None,
            route_applied: false,
            trace: None,
        })
        .unwrap(),
    ))
}

/// 每帧单独一条 record，返回各 record 的完整密文（含长度前缀）与接收端密钥。
fn sealed_records(frames: &[Bytes]) -> (Vec<Vec<u8>>, RecordKey) {
    let (sender, receiver) = record_key_pair(&crate::fabric::auth::FabricKey::loopback());
    let mut nonce = 0;
    let records = frames
        .iter()
        .map(|frame| {
            let mut record = Vec::new();
            seal_records(&sender, &mut nonce, frame, &mut record).unwrap();
            record
        })
        .collect();
    (records, receiver)
}

async fn first_error(wire: Vec<u8>, receiver: RecordKey, reads: usize) -> std::io::Error {
    let mut reader = RecordReader::new(wire.as_slice(), receiver);
    for _ in 0..reads {
        reader
            .read_frame()
            .await
            .expect("frame before the broken record");
    }
    reader.read_frame().await.unwrap_err()
}

fn assert_authentication_failed(error: std::io::Error) {
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    assert_eq!(
        error.to_string(),
        "cluster transport record authentication failed"
    );
}

#[tokio::test]
async fn a_flipped_ciphertext_byte_fails_record_authentication() {
    let (records, receiver) = sealed_records(&[tell(1)]);
    let mut wire = records[0].clone();
    wire[10] ^= 0x01;
    assert_authentication_failed(first_error(wire, receiver, 0).await);
}

#[tokio::test]
async fn a_replayed_record_fails_after_the_original_is_accepted() {
    let (records, receiver) = sealed_records(&[tell(1)]);
    let wire = [records[0].clone(), records[0].clone()].concat();
    assert_authentication_failed(first_error(wire, receiver, 1).await);
}

#[tokio::test]
async fn reordered_records_fail_authentication() {
    let (records, receiver) = sealed_records(&[tell(1), tell(2)]);
    let wire = [records[1].clone(), records[0].clone()].concat();
    assert_authentication_failed(first_error(wire, receiver, 0).await);
}

#[tokio::test]
async fn a_dropped_record_fails_authentication_of_the_next_one() {
    let (records, receiver) = sealed_records(&[tell(1), tell(2), tell(3)]);
    let wire = [records[0].clone(), records[2].clone()].concat();
    assert_authentication_failed(first_error(wire, receiver, 1).await);
}

/// 篡改过的 record 以 protocol 原因关闭 session，被篡改的帧与其后的帧都不交给 handler。
#[tokio::test]
async fn a_tampered_record_closes_the_session_before_the_handler_sees_it() {
    let harness = writer_harness(usize::MAX);
    let session = harness.session.clone();
    let (records, receiver) = sealed_records(&[tell(1), tell(2)]);
    let mut tampered = records[0].clone();
    let last = tampered.len() - 1;
    tampered[last] ^= 0x80;
    let (mut input, output) = tokio::io::duplex(BATCH_BYTES);
    let handler = crate::fabric::CountingHandler::new();
    let ask_handlers = Arc::new(Semaphore::new(crate::fabric::types::ASK_SLOTS));
    let task = tokio::spawn(reader(
        session.clone(),
        RecordReader::new(output, receiver),
        handler.clone(),
        ask_handlers,
    ));
    input
        .write_all(&[tampered, records[1].clone()].concat())
        .await
        .unwrap();
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, task)
        .await
        .expect("the reader stops on a tampered record")
        .unwrap();
    assert!(session.is_closed());
    assert_eq!(handler.tells.load(Ordering::Relaxed), 0);
    assert!(
        session
            .metrics
            .render(&[])
            .contains("kxed_fabric_session_close_total{reason=\"protocol\"} 1")
    );
    session.shutdown().await;
}
