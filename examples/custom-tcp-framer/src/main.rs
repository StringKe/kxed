use kxed::prelude::*;

#[derive(Clone, Copy, Debug)]
struct NewlineFramer;

impl TcpFramer for NewlineFramer {
    fn max_frame_len(&self) -> usize {
        MAX_TCP_PAYLOAD + 1
    }

    fn decoder(&self) -> Box<dyn TcpDecoder> {
        Box::new(NewlineDecoder::default())
    }

    fn encode(
        &self,
        payload: &[u8],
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
        destination.extend_from_slice(payload);
        destination.extend_from_slice(b"\n");
        Ok(())
    }
}

/// `scanned` 是已确认不含换行的前缀长度，partial read 之后只扫描新到的字节。
#[derive(Debug, Default)]
struct NewlineDecoder {
    scanned: usize,
}

impl TcpDecoder for NewlineDecoder {
    fn decode(&mut self, source: &mut BytesMut) -> std::result::Result<Option<Bytes>, AppErr> {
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
        Ok(Some(frame.freeze()))
    }
}

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    let _logs = kxed::logging::init()?;
    App::new()
        .routes(|router| {
            router.route("/", get(|| async { "newline-framed TCP backend\n" }));
        })
        .tcp_framer(NewlineFramer)
        .on_tcp(echo)
        .run()
        .await
}

async fn echo(mut socket: Tcp, _ctx: ConnCtx) -> std::result::Result<(), AppErr> {
    while let Some(frame) = socket.recv().await? {
        socket.send_bytes(frame).map_err(AppErr::from)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newline_framer_handles_partial_and_multiple_frames() {
        let framer = NewlineFramer;
        let mut decoder = framer.decoder();
        let mut input = BytesMut::from(&b"one\ntwo"[..]);
        assert_eq!(decoder.decode(&mut input).unwrap().unwrap(), "one");
        assert!(decoder.decode(&mut input).unwrap().is_none());
        input.extend_from_slice(b"\n");
        assert_eq!(decoder.decode(&mut input).unwrap().unwrap(), "two");

        let mut output = BytesMut::new();
        framer.encode(b"three", &mut output).unwrap();
        assert_eq!(&output[..], b"three\n");
    }

    #[test]
    fn newline_decoder_resumes_after_the_scanned_prefix() {
        let mut decoder = NewlineDecoder::default();
        let mut input = BytesMut::new();
        for byte in b"abc" {
            input.extend_from_slice(&[*byte]);
            assert!(decoder.decode(&mut input).unwrap().is_none());
            assert_eq!(decoder.scanned, input.len());
        }
        input.extend_from_slice(b"\nd\n");
        assert_eq!(decoder.decode(&mut input).unwrap().unwrap(), "abc");
        assert_eq!(decoder.scanned, 0);
        assert_eq!(decoder.decode(&mut input).unwrap().unwrap(), "d");
        assert!(input.is_empty());
    }
}
