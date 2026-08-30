use kxed::prelude::*;

#[derive(Clone, Copy, Debug)]
struct NewlineFramer;

impl TcpFramer for NewlineFramer {
    fn max_frame_len(&self) -> usize {
        MAX_TCP_PAYLOAD + 1
    }

    fn decode(&self, source: &mut BytesMut) -> std::result::Result<Option<Bytes>, AppErr> {
        let Some(newline) = source.iter().position(|byte| *byte == b'\n') else {
            return Ok(None);
        };
        if newline > MAX_TCP_PAYLOAD {
            return Err(AppErr::from(Reject::TooLarge));
        }
        let mut frame = source.split_to(newline + 1);
        frame.truncate(newline);
        Ok(Some(frame.freeze()))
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
            return Err(AppErr::message(
                "newline-delimited payload cannot contain a newline",
            ));
        }
        destination.extend_from_slice(payload);
        destination.extend_from_slice(b"\n");
        Ok(())
    }
}

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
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
        let mut input = BytesMut::from(&b"one\ntwo"[..]);
        assert_eq!(framer.decode(&mut input).unwrap().unwrap(), "one");
        assert!(framer.decode(&mut input).unwrap().is_none());
        input.extend_from_slice(b"\n");
        assert_eq!(framer.decode(&mut input).unwrap().unwrap(), "two");

        let mut output = BytesMut::new();
        framer.encode(b"three", &mut output).unwrap();
        assert_eq!(&output[..], b"three\n");
    }
}
