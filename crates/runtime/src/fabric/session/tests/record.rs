use super::*;
use crate::fabric::types::MAX_PAYLOAD;

fn frame(id: u128, payload_len: usize) -> Bytes {
    encode(&Frame::Tell(
        EnvelopeParts::plain(Envelope {
            id,
            corr: 0,
            kind: 40,
            dest: crate::fabric::types::Dest::Node(NodeId(2)),
            payload: Bytes::from(
                (0..payload_len)
                    .map(|index| (index as u128 + id) as u8)
                    .collect::<Vec<_>>(),
            ),
            want_ack: false,
            trace: id
                .is_multiple_of(2)
                .then_some([id as u8; crate::fabric::types::TRACE_LEN]),
            source: None,
            source_generation: None,
            route_applied: false,
        })
        .unwrap(),
    ))
}

/// 按 `cuts` 把明文流切成若干段，每段单独封成 record（超过上限的段再按上限切）。
fn seal_at(plain: &[u8], cuts: &[usize]) -> (Vec<u8>, RecordKey) {
    let (sender, receiver) = record_key_pair(&crate::fabric::auth::FabricKey::loopback());
    let mut nonce = 0;
    let mut wire = Vec::new();
    let mut start = 0;
    for end in cuts.iter().copied().chain([plain.len()]) {
        seal_records(&sender, &mut nonce, &plain[start..end], &mut wire).unwrap();
        start = end;
    }
    (wire, receiver)
}

async fn read_all(wire: &[u8], receiver: RecordKey, count: usize) -> Vec<Bytes> {
    let mut reader = RecordReader::new(wire, receiver);
    let mut frames = Vec::new();
    for _ in 0..count {
        frames.push(reader.read_frame().await.unwrap());
    }
    frames
}

fn rests(frames: &[Bytes]) -> Vec<Bytes> {
    frames.iter().map(|frame| frame.slice(4..)).collect()
}

#[tokio::test]
async fn one_read_with_several_records_yields_every_frame() {
    let frames = [frame(1, 10), frame(2, 300), frame(3, 0)];
    let plain = frames.concat();
    let (wire, receiver) = seal_at(
        &plain,
        &[frames[0].len(), frames[0].len() + frames[1].len()],
    );
    assert_eq!(read_all(&wire, receiver, 3).await, rests(&frames));
}

#[tokio::test]
async fn a_frame_spanning_records_is_reassembled() {
    let frames = [frame(4, MAX_PAYLOAD), frame(5, 7)];
    assert!(frames[0].len() > MAX_RECORD_PLAIN);
    let (wire, receiver) = seal_at(&frames.concat(), &[]);
    assert_eq!(read_all(&wire, receiver, 2).await, rests(&frames));
}

#[tokio::test]
async fn a_half_frame_followed_by_a_whole_record_is_read_in_order() {
    let frames = [frame(6, 20), frame(7, 500), frame(8, 30)];
    let half = frames[0].len() + frames[1].len() / 2;
    let whole = frames[0].len() + frames[1].len();
    let (wire, receiver) = seal_at(&frames.concat(), &[half, whole]);
    assert_eq!(read_all(&wire, receiver, 3).await, rests(&frames));
}

/// 篡改 tag 的 record 不推进 nonce：即使调用方继续读，也只能拿同一个 nonce 去验后面的 record。
#[tokio::test]
async fn a_tampered_tag_fails_without_advancing_the_nonce() {
    let frames = [frame(9, 10), frame(10, 10)];
    let (mut wire, receiver) = seal_at(&frames.concat(), &[frames[0].len()]);
    let last = wire.len() - 1;
    wire[last] ^= 0x01;
    let mut reader = RecordReader::new(wire.as_slice(), receiver);
    assert_eq!(reader.read_frame().await.unwrap(), frames[0].slice(4..));
    assert_eq!(reader.nonce(), 1);
    let error = reader.read_frame().await.unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    assert_eq!(reader.nonce(), 1);
}

/// 同一段明文按帧边界封 record（明文缓冲为空时到达，走原地切出）与在帧中间封 record（明文缓冲还有半帧，走追加拷贝），读出的帧必须逐字节相同。
#[tokio::test]
async fn zero_copy_and_copied_records_decode_to_the_same_bytes() {
    let frames: Vec<Bytes> = (11..19)
        .map(|id| frame(id, (id as usize * 37) % 900))
        .collect();
    let plain = frames.concat();
    let mut boundaries = Vec::new();
    let mut offset = 0;
    for frame in &frames[..frames.len() - 1] {
        offset += frame.len();
        boundaries.push(offset);
    }
    let mid_frame: Vec<usize> = boundaries.iter().map(|boundary| boundary - 3).collect();
    let (aligned, aligned_key) = seal_at(&plain, &boundaries);
    let (shifted, shifted_key) = seal_at(&plain, &mid_frame);
    let zero_copy = read_all(&aligned, aligned_key, frames.len()).await;
    let copied = read_all(&shifted, shifted_key, frames.len()).await;
    assert_eq!(zero_copy, copied);
    assert_eq!(zero_copy, rests(&frames));
}
