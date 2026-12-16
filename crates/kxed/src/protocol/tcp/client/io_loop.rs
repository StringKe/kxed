use std::collections::HashMap;
use std::fmt::Display;
use std::hash::Hash;
use std::sync::Arc;

use futures_util::{SinkExt, StreamExt};
use parking_lot::Mutex;
use tokio::sync::{mpsc, oneshot, watch, OwnedSemaphorePermit};
use tokio_util::codec::{Decoder, Encoder, FramedRead, FramedWrite};

use super::options::TcpFrameCorrelator;

pub(super) struct WaiterEntry<Resp> {
    pub(super) sender: oneshot::Sender<Resp>,
    pub(super) _permit: OwnedSemaphorePermit,
}

pub(super) type WaiterMap<Id, Resp> = Arc<Mutex<HashMap<Id, WaiterEntry<Resp>>>>;

pub(super) enum WriteStatus {
    Sent,
    NotSent,
    WriteError,
}

pub(super) struct WriteCommand<Req> {
    pub(super) request: Req,
    pub(super) status: oneshot::Sender<WriteStatus>,
}

pub(super) async fn run_read_loop<C, Req, Resp, Id>(
    mut framed: FramedRead<tokio::net::tcp::OwnedReadHalf, C>,
    correlator: Arc<dyn TcpFrameCorrelator<Req, Resp, Id = Id>>,
    waiters: WaiterMap<Id, Resp>,
    push_tx: mpsc::Sender<Resp>,
    alive_tx: Arc<watch::Sender<bool>>,
) where
    C: Decoder<Item = Resp> + Send + 'static,
    <C as Decoder>::Error: Display,
    Req: 'static,
    Resp: Send + 'static,
    Id: Eq + Hash + Clone + Send + Sync + 'static,
{
    while let Some(item) = framed.next().await {
        match item {
            Ok(response) => {
                if let Some(id) = correlator.response_id(&response) {
                    let matched = waiters.lock().remove(&id);
                    if let Some(entry) = matched {
                        let _ = entry.sender.send(response);
                        continue;
                    }
                }
                if push_tx.send(response).await.is_err() {
                    break;
                }
            }
            Err(error) => {
                tracing::warn!(error = %error, "tcp client decode failed, closing session");
                break;
            }
        }
    }
    let _ = alive_tx.send(false);
    waiters.lock().clear();
}

pub(super) async fn run_write_loop<C, Req, Resp, Id>(
    mut framed: FramedWrite<tokio::net::tcp::OwnedWriteHalf, C>,
    mut write_rx: mpsc::Receiver<WriteCommand<Req>>,
    alive_tx: Arc<watch::Sender<bool>>,
    waiters: WaiterMap<Id, Resp>,
) where
    C: Encoder<Req> + Send + 'static,
    <C as Encoder<Req>>::Error: Display,
    Id: Eq + Hash + Clone + Send + Sync + 'static,
{
    while let Some(command) = write_rx.recv().await {
        if !*alive_tx.borrow() {
            let _ = command.status.send(WriteStatus::NotSent);
            continue;
        }
        match framed.send(command.request).await {
            Ok(()) => {
                let _ = command.status.send(WriteStatus::Sent);
            }
            Err(error) => {
                tracing::warn!(error = %error, "tcp client write failed, closing session");
                let _ = command.status.send(WriteStatus::WriteError);
                let _ = alive_tx.send(false);
                waiters.lock().clear();
                break;
            }
        }
    }
}
