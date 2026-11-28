use super::*;
use crate::fabric::auth::{FabricKey, HandshakeRole};
use kxed_core::SecretString;

/// 轮换时 accept 槽认证的会话用另一把 PSK 派生 split，与回环 key 一起覆盖。
fn keys() -> [FabricKey; 2] {
    [
        FabricKey::loopback(),
        FabricKey::from_secret(&SecretString::from("interop-accept-secret-0123456789abc")),
    ]
}

struct Side {
    send: RecordKey,
    recv: RecordKey,
    snow: snow::StatelessTransportState,
}

fn sides(key: &FabricKey) -> (Side, Side) {
    let (mut initiator, mut responder) = noise_pair(key);
    let (send, recv) = record_keys(&mut initiator, HandshakeRole::Initiator);
    let initiator = Side {
        send,
        recv,
        snow: initiator.into_stateless_transport_mode().unwrap(),
    };
    let (send, recv) = record_keys(&mut responder, HandshakeRole::Responder);
    let responder = Side {
        send,
        recv,
        snow: responder.into_stateless_transport_mode().unwrap(),
    };
    (initiator, responder)
}

/// 跨两条以上 record 的明文，最后一条不满。
fn plain() -> Vec<u8> {
    (0..MAX_RECORD_PLAIN * 2 + 100)
        .map(|index| (index % 251) as u8)
        .collect()
}

fn snow_sealed(sender: &snow::StatelessTransportState, plain: &[u8]) -> Vec<u8> {
    let mut wire = Vec::new();
    for (nonce, chunk) in plain.chunks(MAX_RECORD_PLAIN).enumerate() {
        let mut record = vec![0u8; chunk.len() + 16];
        let len = sender
            .write_message(nonce as u64, chunk, &mut record)
            .unwrap();
        wire.extend_from_slice(&(len as u16).to_le_bytes());
        wire.extend_from_slice(&record[..len]);
    }
    wire
}

fn snow_opened(receiver: &snow::StatelessTransportState, mut wire: &[u8]) -> Vec<u8> {
    let mut plain = Vec::new();
    let mut nonce = 0;
    while !wire.is_empty() {
        let len = usize::from(u16::from_le_bytes([wire[0], wire[1]]));
        let mut out = vec![0u8; len];
        let count = receiver
            .read_message(nonce, &wire[2..2 + len], &mut out)
            .unwrap();
        plain.extend_from_slice(&out[..count]);
        nonce += 1;
        wire = &wire[2 + len..];
    }
    plain
}

async fn record_opened(receiver: RecordKey, wire: &[u8], len: usize) -> Vec<u8> {
    let mut reader = RecordReader::new(wire, receiver);
    reader.read_exact(len).await.unwrap().to_vec()
}

/// 握手 split 出的 record 密钥与 snow transport 逐字节互通：两个方向、两把 PSK、跨 65519B record 边界。
#[tokio::test]
async fn record_keys_interoperate_with_the_snow_transport_in_both_directions() {
    let plain = plain();
    for key in keys() {
        let (initiator, responder) = sides(&key);
        for (sender, receiver) in [(&initiator, &responder), (&responder, &initiator)] {
            let mut ours = Vec::new();
            seal_records(&sender.send, &mut 0, &plain, &mut ours).unwrap();
            assert_eq!(
                ours,
                snow_sealed(&sender.snow, &plain),
                "identical wire bytes"
            );
            assert_eq!(snow_opened(&receiver.snow, &ours), plain);
            let theirs = snow_sealed(&sender.snow, &plain);
            assert_eq!(
                record_opened(receiver.recv.clone(), &theirs, plain.len()).await,
                plain
            );
        }
    }
}

#[test]
fn record_nonce_exhaustion_rejects_without_wrapping_or_mutating_input() {
    let (initiator, responder) = sides(&FabricKey::loopback());
    let plain = b"last permitted record";
    let mut nonce = u64::MAX - 1;
    let mut wire = Vec::new();
    seal_records(&initiator.send, &mut nonce, plain, &mut wire).unwrap();
    assert_eq!(nonce, u64::MAX);
    let mut ciphertext = wire[2..].to_vec();
    assert_eq!(
        responder.recv.open(u64::MAX - 1, &mut ciphertext).unwrap(),
        plain
    );
    let before = wire.clone();
    assert!(seal_records(&initiator.send, &mut nonce, plain, &mut wire).is_err());
    assert_eq!(nonce, u64::MAX);
    let mut pending = plain.to_vec();
    assert!(initiator.send.seal(u64::MAX, &mut pending).is_err());
    assert_eq!(pending, plain);
    let mut ciphertext = before[2..].to_vec();
    let original = ciphertext.clone();
    assert!(responder.recv.open(u64::MAX, &mut ciphertext).is_err());
    assert_eq!(ciphertext, original);
}

/// writer 把一批帧跨 record 边界写出，snow 解出的明文与原帧流一致。
#[tokio::test]
async fn a_writer_batch_across_record_boundaries_opens_with_snow() {
    let harness = writer_harness(usize::MAX);
    let mut writer = harness.writer;
    let plain = plain();
    writer.write_contiguous(&plain[..70_000]).await.unwrap();
    writer.write_contiguous(&plain[70_000..]).await.unwrap();
    assert_eq!(harness.writes.lock().plain(), plain);
    assert_eq!(harness.writes.lock().plain_calls().concat(), plain);
}
