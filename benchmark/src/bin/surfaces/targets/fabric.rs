use crate::load::{CallFuture, Client, Outcome, Target};
use bytes::Bytes;
use kxed_fabric::{AskErr, Dest, EchoHandler, FabricHandle};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

const ASK_KIND: u16 = 40;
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
                        Ok(Box::new(Ask {
                            handle,
                            sequence: 0,
                        }) as Box<dyn Client>)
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

fn check(sent: &Bytes, reply: &[u8]) -> Result<(), String> {
    if reply != sent.as_ref() {
        return Err("echo reply does not match the request".into());
    }
    Ok(())
}

struct Ask {
    handle: FabricHandle,
    sequence: u64,
}

impl Client for Ask {
    fn call(&mut self) -> CallFuture<'_> {
        Box::pin(async move {
            self.sequence += 1;
            let payload = Bytes::copy_from_slice(&self.sequence.to_le_bytes());
            match self
                .handle
                .ask(Dest::Local, ASK_KIND, payload.clone(), ASK_DEADLINE)
                .await
            {
                Ok(reply) => check(&payload, &reply).map(|()| Outcome::Accepted),
                Err(AskErr::Busy | AskErr::Overloaded) => Ok(Outcome::Rejected),
                Err(error) => Err(format!("local ask: {error:?}")),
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
