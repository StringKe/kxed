use super::support::payload;
use crate::load::{CallFuture, Client, Outcome, Target};
use bytes::Bytes;
use kxed_runtime::fabric::{tcp_pair, AskError, Dest, EchoHandler, FabricHandle};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

const ASK_KIND: u16 = 40;
const SESSION_PAYLOAD_BYTES: usize = 64;
const ASK_DEADLINE: Duration = Duration::from_secs(1);

type Echo = (Bytes, oneshot::Sender<Bytes>);

/// kxed 模式是本机 mailbox 的 ask 往返（B2）；tokio 模式是单个消费任务上的 bounded `mpsc` 加 `oneshot`（B0），差值是 Fabric 分发与 Reply lane 的开销。
pub(super) async fn setup(mode: String) -> Result<Target, String> {
    match mode.as_str() {
        "kxed" => {
            let handle = FabricHandle::local_only(Arc::new(EchoHandler)).await;
            let stop = handle.clone();
            Ok(Target::new(
                move || {
                    let handle = handle.clone();
                    Box::pin(async move {
                        Ok(Box::new(Ask::new(handle, Dest::Local, 8)) as Box<dyn Client>)
                    })
                },
                Box::pin(async move {
                    stop.shutdown().await;
                    Ok(())
                }),
            ))
        }
        "tokio" => {
            let (sender, mut receiver) = mpsc::channel::<Echo>(256);
            let server = tokio::spawn(async move {
                while let Some((payload, reply)) = receiver.recv().await {
                    let _ = reply.send(payload);
                }
            });
            Ok(Target::new(
                move || {
                    let sender = sender.clone();
                    Box::pin(async move {
                        Ok(Box::new(Channel {
                            sender,
                            sequence: 0,
                        }) as Box<dyn Client>)
                    })
                },
                Box::pin(async move {
                    server.abort();
                    Ok(())
                }),
            ))
        }
        other => Err(format!("S1 has no mode {other}")),
    }
}

/// kxed 模式经两个 Fabric 之间的回环 TCP session 做 64B ask（与 O3 同一条 Reply lane）；tokio 模式是 S7 的裸 `TcpListener` 长度前缀 echo。
pub(super) async fn setup_session(mode: String) -> Result<Target, String> {
    match mode.as_str() {
        "kxed" => {
            let (caller, peer) = tcp_pair(Arc::new(EchoHandler), Arc::new(EchoHandler))
                .await
                .map_err(|error| error.to_string())?;
            let dest = Dest::Node(peer.local_id());
            let stop = caller.clone();
            Ok(Target::new(
                move || {
                    let (caller, dest) = (caller.clone(), dest.clone());
                    Box::pin(async move {
                        Ok(Box::new(Ask::new(caller, dest, SESSION_PAYLOAD_BYTES))
                            as Box<dyn Client>)
                    })
                },
                Box::pin(async move {
                    stop.shutdown().await;
                    peer.shutdown().await;
                    Ok(())
                }),
            ))
        }
        "tokio" => super::tcp::setup(mode).await,
        other => Err(format!("S2 has no mode {other}")),
    }
}

fn check(sent: &Bytes, reply: &[u8]) -> Result<(), String> {
    if reply != sent.as_ref() {
        return Err("echo reply does not match the request".into());
    }
    Ok(())
}

struct Ask {
    handle: FabricHandle,
    dest: Dest,
    size: usize,
    sequence: u64,
}

impl Ask {
    fn new(handle: FabricHandle, dest: Dest, size: usize) -> Self {
        Self {
            handle,
            dest,
            size,
            sequence: 0,
        }
    }
}

impl Client for Ask {
    fn call(&mut self) -> CallFuture<'_> {
        Box::pin(async move {
            self.sequence += 1;
            let payload = Bytes::from(payload(self.sequence, self.size));
            match self
                .handle
                .ask(self.dest.clone(), ASK_KIND, payload.clone(), ASK_DEADLINE)
                .await
            {
                Ok(reply) => check(&payload, &reply).map(|()| Outcome::Accepted),
                Err(AskError::Busy | AskError::Overloaded) => Ok(Outcome::Rejected),
                Err(error) => Err(format!("ask: {error:?}")),
            }
        })
    }
}

struct Channel {
    sender: mpsc::Sender<Echo>,
    sequence: u64,
}

impl Client for Channel {
    fn call(&mut self) -> CallFuture<'_> {
        Box::pin(async move {
            self.sequence += 1;
            let payload = Bytes::copy_from_slice(&self.sequence.to_le_bytes());
            let (reply, received) = oneshot::channel();
            self.sender
                .send((payload.clone(), reply))
                .await
                .map_err(|_| "echo task stopped".to_string())?;
            let reply = received
                .await
                .map_err(|_| "echo task dropped the reply".to_string())?;
            check(&payload, &reply).map(|()| Outcome::Accepted)
        })
    }
}
