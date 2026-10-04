#![no_main]

use bytes::Bytes;
use kxed_event::{decode_event_frame, encode_event_frame};

// postcard 接受冗长 varint，同一帧可有多种字节形式，所以不变式是重编码后解码得到同一帧，而不是逐字节相等。
libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let frame = Bytes::copy_from_slice(data);
    if let Ok(decoded) = decode_event_frame(&frame) {
        let encoded = encode_event_frame(decoded.identity, decoded.version, &decoded.payload)
            .expect("a decoded frame fits the payload limit");
        assert_eq!(
            decode_event_frame(&encoded).expect("re-encoded frame decodes"),
            decoded
        );
    }
});
