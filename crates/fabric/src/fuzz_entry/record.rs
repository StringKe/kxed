use crate::codec::{decode_rest, MAX_FRAME_REST};
use crate::session::{seal_records, transport_pair, RecordReader, MAX_RECORD_PLAIN};
use bytes::Bytes;
use snow::StatelessTransportState;
use std::future::Future;
use std::io;
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll, Waker};

type Pair = (Arc<StatelessTransportState>, Arc<StatelessTransportState>);

fn pair() -> &'static Pair {
    static PAIR: OnceLock<Pair> = OnceLock::new();
    PAIR.get_or_init(|| transport_pair(super::loopback_key()))
}

/// 内存里的 `&[u8]` 读到底只会返回数据或 EOF，不会挂起，无需 runtime。
fn ready<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("an in-memory record reader never waits"),
    }
}

/// 首字节选模式：偶数把其余字节当作密文直接读，任何结果都必须是错误（无法伪造 record）；
/// 奇数把其余字节当作明文帧流，经 initiator 封装后由 responder 逐帧读出，与按长度前缀手切的结果比对。
pub fn record(data: &[u8]) -> bool {
    let Some((mode, rest)) = data.split_first() else {
        return false;
    };
    let (initiator, responder) = pair();
    if mode % 2 == 0 {
        let mut reader = RecordReader::new(rest, responder.clone());
        let error = ready(reader.read_frame()).expect_err("forged ciphertext was accepted");
        assert!(matches!(
            error.kind(),
            io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof
        ));
        return false;
    }
    let mut nonce = 0;
    let mut cipher = Vec::new();
    seal_records(initiator, &mut nonce, rest, &mut cipher).expect("records are sealed");
    assert_eq!(nonce as usize, rest.len().div_ceil(MAX_RECORD_PLAIN));
    let mut reader = RecordReader::new(&cipher[..], responder.clone());
    let mut plain = rest;
    let mut frames = 0;
    loop {
        let read = ready(reader.read_frame());
        let expected = next_frame(&mut plain);
        match (read, expected) {
            (Ok(frame), Ok(expected)) => {
                assert_eq!(frame, expected);
                let _ = decode_rest(frame);
                frames += 1;
            }
            (Err(error), Err(kind)) => {
                assert_eq!(error.kind(), kind);
                return frames > 0;
            }
            (read, expected) => panic!("record reader {read:?}, expected {expected:?}"),
        }
    }
}

fn next_frame(plain: &mut &[u8]) -> Result<Bytes, io::ErrorKind> {
    let Some((prefix, body)) = plain.split_first_chunk::<4>() else {
        return Err(io::ErrorKind::UnexpectedEof);
    };
    let length = u32::from_le_bytes(*prefix) as usize;
    if length == 0 || length > MAX_FRAME_REST {
        return Err(io::ErrorKind::InvalidData);
    }
    if body.len() < length {
        return Err(io::ErrorKind::UnexpectedEof);
    }
    let frame = Bytes::copy_from_slice(&body[..length]);
    *plain = &body[length..];
    Ok(frame)
}

pub(super) fn seeds() -> Vec<(&'static str, Vec<u8>)> {
    let mut plain = vec![1u8];
    for frame in super::frame_seeds() {
        plain.extend_from_slice(&(frame.1.len() as u32).to_le_bytes());
        plain.extend_from_slice(&frame.1);
    }
    // 另一次握手的会话密钥：结构合法、但 `pair()` 的 responder 解不开的密文。
    let (stranger, _) = transport_pair(super::loopback_key());
    let mut nonce = 0;
    let mut cipher = vec![0u8];
    seal_records(&stranger, &mut nonce, &plain[1..], &mut cipher).expect("seed records");
    vec![("fabric_record", plain), ("fabric_record", cipher)]
}
