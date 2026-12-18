use crate::mesh::codec::{build_frame_codec, FrameEncoder};
use crate::mesh::config::DEFAULT_MAX_FRAME_BYTES;
use crate::mesh::error::MeshError;
use crate::mesh::protocol::MeshFrame;
use crate::mesh::stream::MeshStream;
use crate::mesh::types::MeshDirection;
use kxed_core::SecretString;
use tokio::sync::mpsc;

const PSK: &str = "0123456789abcdef0123456789abcdef";

fn codec(e2e: bool) -> (FrameEncoder, crate::mesh::codec::FrameDecoder) {
    let psk = SecretString::from(PSK.to_owned());
    build_frame_codec(
        DEFAULT_MAX_FRAME_BYTES,
        256,
        e2e,
        &psk,
        &psk,
        MeshDirection::Outbound,
        &[1u8; 16],
        &[2u8; 16],
    )
}

#[test]
fn encoder_rejects_compressible_frame_whose_raw_size_exceeds_limit() {
    for e2e in [false, true] {
        let (mut enc, _dec) = codec(e2e);
        let frame = MeshFrame::StreamItem {
            id: 1,
            data: vec![0u8; DEFAULT_MAX_FRAME_BYTES + 4096],
        };
        // 接收端按解压后大小限流，发送端必须同口径拒绝，否则会话会被对端判为协议错误。
        match enc.encode(&frame) {
            Err(MeshError::FrameTooLarge { size, limit }) => {
                assert!(size > DEFAULT_MAX_FRAME_BYTES);
                assert_eq!(limit, DEFAULT_MAX_FRAME_BYTES);
            }
            other => panic!("e2e={e2e}: expected FrameTooLarge, got {other:?}"),
        }
    }
}

#[tokio::test]
async fn max_item_bytes_is_the_exact_send_bytes_boundary() {
    for e2e in [false, true] {
        let (frame_tx, mut frame_rx) = mpsc::channel(4);
        let (stream, _entry) = MeshStream::new(
            u64::MAX,
            frame_tx,
            4,
            DEFAULT_MAX_FRAME_BYTES,
            Box::new(|| {}),
        );
        let (mut enc, _dec) = codec(e2e);
        let max = stream.max_item_bytes();

        stream.send_bytes(vec![0xA5; max]).await.expect("at limit");
        let frame = frame_rx.recv().await.expect("queued frame");
        enc.encode(&frame)
            .expect("real encode path accepts max_item_bytes");

        let err = stream
            .send_bytes(vec![0xA5; max + 1])
            .await
            .expect_err("one byte over");
        assert!(matches!(err, MeshError::FrameTooLarge { .. }), "{err:?}");
    }
}

#[test]
fn compression_preserves_the_plain_frame_size_boundary() {
    use crate::mesh::codec::build_frame_codec;
    use crate::mesh::error::MeshError;
    use crate::mesh::protocol::MeshFrame;
    use crate::mesh::types::MeshDirection;
    use crate::proptest_support::Rng;

    let unused = SecretString::from(String::new());
    let mut rng = Rng::new(0xd235_b053);
    for id in [0, 127, 128, u64::MAX] {
        for len in [127, 128, 16_383, 16_384] {
            let varied = (0..len).map(|_| rng.next_u64() as u8).collect();
            for data in [vec![0; len], varied] {
                let frame = MeshFrame::StreamItem { id, data };
                let raw = postcard::to_stdvec(&frame).unwrap().len();
                for threshold in [0, 32] {
                    for limit in [raw - 1, raw, raw + 1] {
                        let (mut encoder, mut decoder) = build_frame_codec(
                            limit,
                            threshold,
                            false,
                            &unused,
                            &unused,
                            MeshDirection::Outbound,
                            &[0; 16],
                            &[1; 16],
                        );
                        let result = encoder.encode(&frame);
                        if raw > limit {
                            assert_eq!(
                                result,
                                Err(MeshError::FrameTooLarge { size: raw, limit }),
                                "id={id}, threshold={threshold}, raw={raw}"
                            );
                        } else {
                            let bytes = result.unwrap();
                            assert!(bytes.len() <= limit);
                            assert_eq!(decoder.decode(&bytes).unwrap(), frame);
                        }
                    }
                }
            }
        }
    }
}
