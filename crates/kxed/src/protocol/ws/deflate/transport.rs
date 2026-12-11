//! 基于 RFC 7692 `permessage-deflate` 的 `Sink<Message>` 与 `Stream<Result<Message, axum::Error>>`。

use super::codec::{
    compress_payload, decompress_payload, encode_server_frame, read_client_frame, OP_BINARY,
    OP_CLOSE, OP_CONT, OP_PING, OP_PONG, OP_TEXT,
};
use axum::extract::ws::{CloseFrame, Message, Utf8Bytes};
use bytes::Bytes;
use futures_util::{Sink, Stream};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::Mutex;
use tungstenite::error::{CapacityError, ProtocolError};

type BoxFuture<T> = Pin<Box<dyn std::future::Future<Output = T> + Send>>;

pub(crate) fn split_deflate_socket<IO>(io: IO, max_payload: usize) -> (DeflateSink, DeflateStream)
where
    IO: AsyncRead + AsyncWrite + Send + 'static,
{
    let (reader, writer) = tokio::io::split(io);
    let writer: Arc<Mutex<Box<dyn AsyncWrite + Send + Unpin>>> =
        Arc::new(Mutex::new(Box::new(writer)));
    let sink = DeflateSink {
        writer: writer.clone(),
        pending: None,
    };
    let stream = DeflateStream {
        state: Some(Box::new(ReaderState {
            reader: Box::new(BufReader::with_capacity(
                super::super::WEBSOCKET_READ_BUFFER,
                reader,
            )),
            writer,
            max_payload,
            closed: false,
            fragment: None,
        })),
        reading: None,
    };
    (sink, stream)
}

pub(crate) struct DeflateSink {
    writer: Arc<Mutex<Box<dyn AsyncWrite + Send + Unpin>>>,
    pending: Option<BoxFuture<Result<(), std::io::Error>>>,
}

impl DeflateSink {
    fn poll_pending(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), std::io::Error>> {
        if let Some(fut) = &mut self.pending {
            match fut.as_mut().poll(cx) {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(result) => {
                    self.pending = None;
                    return Poll::Ready(result);
                }
            }
        }
        Poll::Ready(Ok(()))
    }
}

impl Sink<Message> for DeflateSink {
    type Error = std::io::Error;

    fn poll_ready(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.poll_pending(cx)
    }

    fn start_send(mut self: Pin<&mut Self>, item: Message) -> Result<(), Self::Error> {
        let encoded = encode_outbound_message(&item);
        let writer = self.writer.clone();
        self.pending = Some(Box::pin(async move {
            let mut guard = writer.lock().await;
            guard.write_all(&encoded).await?;
            guard.flush().await
        }));
        Ok(())
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.poll_pending(cx)
    }

    fn poll_close(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.poll_pending(cx)
    }
}

pub(crate) fn encode_outbound_message(message: &Message) -> Vec<u8> {
    match message {
        Message::Text(text) => {
            let raw = text.as_bytes();
            match compress_payload(raw) {
                Some(compressed) => encode_server_frame(true, true, OP_TEXT, &compressed),
                None => encode_server_frame(true, false, OP_TEXT, raw),
            }
        }
        Message::Binary(bytes) => match compress_payload(bytes) {
            Some(compressed) => encode_server_frame(true, true, OP_BINARY, &compressed),
            None => encode_server_frame(true, false, OP_BINARY, bytes),
        },
        Message::Ping(payload) => encode_server_frame(true, false, OP_PING, payload),
        Message::Pong(payload) => encode_server_frame(true, false, OP_PONG, payload),
        Message::Close(frame) => {
            let mut payload = Vec::new();
            if let Some(frame) = frame {
                payload.extend_from_slice(&frame.code.to_be_bytes());
                payload.extend_from_slice(frame.reason.as_bytes());
            }
            encode_server_frame(true, false, OP_CLOSE, &payload)
        }
    }
}

struct FragmentBuffer {
    opcode: u8,
    compressed: bool,
    bytes: Vec<u8>,
}

struct ReaderState {
    reader: Box<dyn AsyncRead + Send + Unpin>,
    writer: Arc<Mutex<Box<dyn AsyncWrite + Send + Unpin>>>,
    max_payload: usize,
    closed: bool,
    fragment: Option<FragmentBuffer>,
}

type ReadNextFuture = BoxFuture<(Box<ReaderState>, Option<Result<Message, axum::Error>>)>;

pub(crate) struct DeflateStream {
    state: Option<Box<ReaderState>>,
    reading: Option<ReadNextFuture>,
}

impl Stream for DeflateStream {
    type Item = Result<Message, axum::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.reading.is_none() {
            let Some(state) = self.state.take() else {
                return Poll::Ready(None);
            };
            self.reading = Some(Box::pin(async move {
                let mut state = state;
                let item = read_next_message(&mut state).await;
                (state, item)
            }));
        }
        let fut = self.reading.as_mut().expect("reading future initialized");
        match fut.as_mut().poll(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready((state, item)) => {
                self.reading = None;
                self.state = Some(state);
                Poll::Ready(item)
            }
        }
    }
}

async fn read_next_message(state: &mut ReaderState) -> Option<Result<Message, axum::Error>> {
    if state.closed {
        return None;
    }
    loop {
        let frame = match read_client_frame(&mut state.reader, state.max_payload).await {
            Ok(Some(frame)) => frame,
            Ok(None) => {
                state.closed = true;
                return None;
            }
            Err(error) => {
                state.closed = true;
                return Some(Err(axum::Error::new(error)));
            }
        };
        match frame.opcode {
            OP_PING => {
                let pong = encode_server_frame(true, false, OP_PONG, &frame.payload);
                let mut writer = state.writer.lock().await;
                let _ = writer.write_all(&pong).await;
                let _ = writer.flush().await;
                return Some(Ok(Message::Ping(Bytes::from(frame.payload))));
            }
            OP_PONG => return Some(Ok(Message::Pong(Bytes::from(frame.payload)))),
            OP_CLOSE => {
                state.closed = true;
                let close_reply = encode_server_frame(true, false, OP_CLOSE, &frame.payload);
                let mut writer = state.writer.lock().await;
                let _ = writer.write_all(&close_reply).await;
                let _ = writer.flush().await;
                return Some(Ok(Message::Close(parse_close_frame(&frame.payload))));
            }
            OP_TEXT | OP_BINARY => {
                if state.fragment.is_some() {
                    state.closed = true;
                    return Some(Err(axum::Error::new(tungstenite::Error::Protocol(
                        ProtocolError::ExpectedFragment(
                            tungstenite::protocol::frame::coding::Data::Continue,
                        ),
                    ))));
                }
                if frame.fin {
                    return Some(finish_data_message(
                        frame.opcode,
                        frame.rsv1,
                        frame.payload,
                        state.max_payload,
                    ));
                }
                state.fragment = Some(FragmentBuffer {
                    opcode: frame.opcode,
                    compressed: frame.rsv1,
                    bytes: frame.payload,
                });
            }
            OP_CONT => {
                if frame.rsv1 {
                    state.closed = true;
                    return Some(Err(axum::Error::new(tungstenite::Error::Protocol(
                        ProtocolError::NonZeroReservedBits,
                    ))));
                }
                let Some(buf) = state.fragment.as_mut() else {
                    state.closed = true;
                    return Some(Err(axum::Error::new(tungstenite::Error::Protocol(
                        ProtocolError::UnexpectedContinueFrame,
                    ))));
                };
                if buf.bytes.len().saturating_add(frame.payload.len()) > state.max_payload {
                    let size = buf.bytes.len().saturating_add(frame.payload.len());
                    state.closed = true;
                    return Some(Err(axum::Error::new(tungstenite::Error::Capacity(
                        CapacityError::MessageTooLong {
                            size,
                            max_size: state.max_payload,
                        },
                    ))));
                }
                buf.bytes.extend_from_slice(&frame.payload);
                if frame.fin {
                    let buf = state.fragment.take().expect("fragment buffer present");
                    return Some(finish_data_message(
                        buf.opcode,
                        buf.compressed,
                        buf.bytes,
                        state.max_payload,
                    ));
                }
            }
            other => {
                state.closed = true;
                return Some(Err(axum::Error::new(tungstenite::Error::Protocol(
                    ProtocolError::InvalidOpcode(other),
                ))));
            }
        }
    }
}

fn finish_data_message(
    opcode: u8,
    compressed: bool,
    payload: Vec<u8>,
    max_payload: usize,
) -> Result<Message, axum::Error> {
    let bytes = if compressed {
        decompress_payload(&payload, max_payload).map_err(axum::Error::new)?
    } else {
        payload
    };
    match opcode {
        OP_TEXT => match String::from_utf8(bytes) {
            Ok(text) => Ok(Message::Text(Utf8Bytes::from(text))),
            Err(err) => Err(axum::Error::new(tungstenite::Error::Utf8(
                err.utf8_error().to_string(),
            ))),
        },
        _ => Ok(Message::Binary(Bytes::from(bytes))),
    }
}

fn parse_close_frame(payload: &[u8]) -> Option<CloseFrame> {
    if payload.len() < 2 {
        return None;
    }
    let code = u16::from_be_bytes([payload[0], payload[1]]);
    let reason = std::str::from_utf8(&payload[2..]).unwrap_or_default();
    Some(CloseFrame {
        code,
        reason: Utf8Bytes::from(reason.to_owned()),
    })
}
