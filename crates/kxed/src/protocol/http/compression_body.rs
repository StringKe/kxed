//! 流式压缩的 `AsyncBufRead` 适配（`BodyBufReader`）与 `http_body::Body` 包装（`EncodedBody`）。

use bytes::{Bytes, BytesMut};
use http_body::{Body as HttpBody, Frame};
use kxed_core::http::{Body, BoxError};
use pin_project_lite::pin_project;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use tokio::io::{AsyncBufRead, AsyncRead, ReadBuf};

const STREAM_CHUNK_SIZE: usize = 8 * 1024;

pub(super) struct BodyBufReader {
    body: Body,
    chunk: Bytes,
    eof: bool,
}

impl BodyBufReader {
    pub(super) fn new(body: Body) -> Self {
        Self {
            body,
            chunk: Bytes::new(),
            eof: false,
        }
    }
}

impl AsyncBufRead for BodyBufReader {
    fn poll_fill_buf(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<&[u8]>> {
        let this = self.get_mut();
        loop {
            if !this.chunk.is_empty() || this.eof {
                return Poll::Ready(Ok(this.chunk.as_ref()));
            }
            match Pin::new(&mut this.body).poll_frame(cx) {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(None) => {
                    this.eof = true;
                    return Poll::Ready(Ok(&[]));
                }
                Poll::Ready(Some(Err(err))) => {
                    return Poll::Ready(Err(io::Error::other(err)));
                }
                Poll::Ready(Some(Ok(frame))) => {
                    if let Ok(data) = frame.into_data()
                        && !data.is_empty()
                    {
                        this.chunk = data;
                        return Poll::Ready(Ok(this.chunk.as_ref()));
                    }
                }
            }
        }
    }

    fn consume(mut self: Pin<&mut Self>, amt: usize) {
        let len = amt.min(self.chunk.len());
        let _ = self.chunk.split_to(len);
    }
}

impl AsyncRead for BodyBufReader {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let available = match self.as_mut().poll_fill_buf(cx) {
            Poll::Ready(Ok(slice)) => slice,
            Poll::Ready(Err(err)) => return Poll::Ready(Err(err)),
            Poll::Pending => return Poll::Pending,
        };
        let take = available.len().min(buf.remaining());
        buf.put_slice(&available[..take]);
        self.consume(take);
        Poll::Ready(Ok(()))
    }
}

pin_project! {
    pub(super) struct EncodedBody<E> {
        #[pin]
        encoder: E,
        done: bool,
    }
}

impl<E> EncodedBody<E> {
    pub(super) fn new(encoder: E) -> Self {
        Self {
            encoder,
            done: false,
        }
    }
}

impl<E: AsyncRead> HttpBody for EncodedBody<E> {
    type Data = Bytes;
    type Error = BoxError;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        let this = self.project();
        if *this.done {
            return Poll::Ready(None);
        }
        let mut buf = BytesMut::with_capacity(STREAM_CHUNK_SIZE);
        buf.resize(STREAM_CHUNK_SIZE, 0);
        let mut read_buf = ReadBuf::new(&mut buf);
        match this.encoder.poll_read(cx, &mut read_buf) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Err(err)) => {
                *this.done = true;
                Poll::Ready(Some(Err(Box::new(err))))
            }
            Poll::Ready(Ok(())) => {
                let filled = read_buf.filled().len();
                if filled == 0 {
                    *this.done = true;
                    Poll::Ready(None)
                } else {
                    buf.truncate(filled);
                    Poll::Ready(Some(Ok(Frame::data(buf.freeze()))))
                }
            }
        }
    }
}
