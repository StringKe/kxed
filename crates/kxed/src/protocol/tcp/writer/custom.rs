use super::{Idle, bounded_write, next_frame};
use crate::AppErr;
use crate::outbound::ClientFrameReceiver;
use crate::protocol::MAX_TCP_PAYLOAD;
use crate::protocol::tcp::TcpEncoder;
use crate::protocol::tls::tcp_io::TcpWriteHalf;
use bytes::BytesMut;
use kxed_core::http::StatusCode;
use tokio::io::AsyncWriteExt;
use tokio::sync::watch;

pub(super) async fn custom_and_shutdown<W: TcpWriteHalf>(
    write: &mut W,
    receiver: &mut ClientFrameReceiver,
    termination: watch::Receiver<bool>,
    encoder: Box<dyn TcpEncoder>,
    max_frame_len: usize,
) -> std::result::Result<(), AppErr> {
    custom_tcp_writer(write, receiver, termination, encoder, max_frame_len).await?;
    bounded_write(write.shutdown()).await
}

pub(super) async fn custom_tcp_writer<W: TcpWriteHalf>(
    write: &mut W,
    receiver: &mut ClientFrameReceiver,
    mut termination: watch::Receiver<bool>,
    mut encoder: Box<dyn TcpEncoder>,
    max_frame_len: usize,
) -> std::result::Result<(), AppErr> {
    let mut framed = BytesMut::new();
    let failed = |write: &W| write.peer_failed();
    loop {
        let queued = match next_frame(receiver, &mut termination, &*write, &failed).await {
            Idle::Frame(queued) => queued,
            Idle::Closed => break,
            Idle::Departed => return Ok(()),
        };
        let (frame, _permits) = queued.into_parts();
        let bytes = frame.into_binary_payload()?;
        if bytes.len() > MAX_TCP_PAYLOAD {
            return Err(AppErr::new(
                StatusCode::BAD_REQUEST,
                "TCP frame payload exceeds 64KiB",
            ));
        }
        framed.clear();
        if let Err(error) = kxed_core::within_handler(|| encoder.encode(bytes, &mut framed)) {
            log_framer_encode_failed(&error);
            return Err(error);
        }
        // 越界输出是应用 codec 的缺陷而不是对端问题，必须与 encode 报错同级可见。
        if framed.is_empty() || framed.len() > max_frame_len {
            let error = AppErr::wiring(format_args!(
                "TCP codec encoded {} bytes outside its 1..={} wire bound",
                framed.len(),
                max_frame_len
            ));
            log_framer_encode_failed(&error);
            return Err(error);
        }
        bounded_write(async {
            write.write_all(&framed).await?;
            write.flush().await
        })
        .await?;
    }
    Ok(())
}

fn log_framer_encode_failed(error: &AppErr) {
    tracing::error!(
        category = "app_error",
        status = error.status().as_u16(),
        handler = "codec",
        protocol = "tcp",
        lifecycle = "encode",
        "protocol codec failed"
    );
}
