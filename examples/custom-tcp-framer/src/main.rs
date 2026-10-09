use kxed::bytes::BytesMut;
use kxed::error::Reject;
use kxed::limits::MAX_TCP_PAYLOAD;
use kxed::net::codec::{Decoder, Encoder};
use kxed::net::{Tcp, TcpService};
use kxed::prelude::*;

/// 每帧以 `\n` 结束。`scanned` 是已确认不含换行的前缀长度，partial read 之后只扫描新到的字节。
#[derive(Debug, Default)]
struct NewlineCodec {
    scanned: usize,
}

impl Decoder for NewlineCodec {
    type Item = BytesMut;
    type Error = AppErr;

    fn decode(&mut self, source: &mut BytesMut) -> std::result::Result<Option<BytesMut>, AppErr> {
        let Some(offset) = source[self.scanned..]
            .iter()
            .position(|byte| *byte == b'\n')
        else {
            self.scanned = source.len();
            return Ok(None);
        };
        let newline = self.scanned + offset;
        self.scanned = 0;
        if newline > MAX_TCP_PAYLOAD {
            return Err(AppErr::from(Reject::TooLarge));
        }
        let mut frame = source.split_to(newline + 1);
        frame.truncate(newline);
        Ok(Some(frame))
    }
}

impl Encoder<Bytes> for NewlineCodec {
    type Error = AppErr;

    fn encode(
        &mut self,
        payload: Bytes,
        destination: &mut BytesMut,
    ) -> std::result::Result<(), AppErr> {
        if payload.len() > MAX_TCP_PAYLOAD {
            return Err(AppErr::from(Reject::TooLarge));
        }
        if payload.contains(&b'\n') {
            return Err(AppErr::internal(
                "newline-delimited payload cannot contain a newline",
            ));
        }
        destination.extend_from_slice(&payload);
        destination.extend_from_slice(b"\n");
        Ok(())
    }
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .routes(|router| {
            router.route("/", get(|| async { "newline-framed TCP backend\n" }));
        })
        .tcp(
            "lines",
            TcpService::new(echo)
                .codec(NewlineCodec::default)
                .max_frame_len(MAX_TCP_PAYLOAD + 1),
        )
        .run()
        .await
}

async fn echo(mut socket: Tcp) -> std::result::Result<(), AppErr> {
    while let Some(frame) = socket.recv().await? {
        socket.send_bytes(frame)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newline_codec_handles_partial_and_multiple_frames() {
        let mut codec = NewlineCodec::default();
        let mut input = BytesMut::from(&b"one\ntwo"[..]);
        assert_eq!(codec.decode(&mut input).unwrap().unwrap(), "one");
        assert!(codec.decode(&mut input).unwrap().is_none());
        input.extend_from_slice(b"\n");
        assert_eq!(codec.decode(&mut input).unwrap().unwrap(), "two");

        let mut output = BytesMut::new();
        codec
            .encode(Bytes::from_static(b"three"), &mut output)
            .unwrap();
        assert_eq!(&output[..], b"three\n");
    }

    #[test]
    fn newline_codec_resumes_after_the_scanned_prefix() {
        let mut codec = NewlineCodec::default();
        let mut input = BytesMut::new();
        for byte in b"abc" {
            input.extend_from_slice(&[*byte]);
            assert!(codec.decode(&mut input).unwrap().is_none());
            assert_eq!(codec.scanned, input.len());
        }
        input.extend_from_slice(b"\nd\n");
        assert_eq!(codec.decode(&mut input).unwrap().unwrap(), "abc");
        assert_eq!(codec.scanned, 0);
        assert_eq!(codec.decode(&mut input).unwrap().unwrap(), "d");
        assert!(input.is_empty());
    }
}
