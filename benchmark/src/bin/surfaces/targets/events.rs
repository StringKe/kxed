use super::support::{IO_LIMIT, config, text};
use crate::load::{CallFuture, Client, Outcome, Target};
use kxed::error::Reject;
use kxed::prelude::*;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use tokio::sync::mpsc;

#[event]
struct S10Ping {
    client: u64,
    sequence: u64,
}

type Waiters = Mutex<HashMap<u64, mpsc::UnboundedSender<u64>>>;

/// listener 由 inventory 全局注册，按 client id 把收到的序号交回发起的客户端。
static WAITERS: LazyLock<Waiters> = LazyLock::new(Waiters::default);
static NEXT_CLIENT: AtomicU64 = AtomicU64::new(0);

#[on(S10Ping)]
async fn deliver(event: S10Ping) {
    deliver_to(&WAITERS, event.client, event.sequence);
}

fn deliver_to(waiters: &Waiters, client: u64, sequence: u64) {
    let waiters = waiters.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(sender) = waiters.get(&client) {
        let _ = sender.send(sequence);
    }
}

/// kxed 模式是 `emit` 到本进程 `#[on]` listener 的往返；tokio 模式是同一回送路径前用单个消费任务的 bounded `mpsc` 代替 Event 分发。
pub(super) async fn setup(mode: String) -> Result<Target, String> {
    let (control, stop): (Delivery, crate::load::StopFuture) = match mode.as_str() {
        "kxed" => {
            let running = App::new()
                .config(config(&[])?)
                .start()
                .await
                .map_err(text)?;
            (
                Delivery::Event(running.app().clone()),
                Box::pin(async move { running.shutdown().await.map_err(text) }),
            )
        }
        "tokio" => {
            let (sender, mut receiver) = mpsc::channel::<(u64, u64)>(1024);
            let consumer = tokio::spawn(async move {
                while let Some((client, sequence)) = receiver.recv().await {
                    deliver_to(&WAITERS, client, sequence);
                }
            });
            (
                Delivery::Channel(sender),
                Box::pin(async move {
                    consumer.abort();
                    Ok(())
                }),
            )
        }
        other => return Err(format!("S10 has no mode {other}")),
    };
    Ok(Target::new(
        move || {
            let control = control.clone();
            Box::pin(async move { Ok(Box::new(Ping::register(control)) as Box<dyn Client>) })
        },
        stop,
    ))
}

#[derive(Clone)]
enum Delivery {
    Event(AppCtx),
    Channel(mpsc::Sender<(u64, u64)>),
}

struct Ping {
    client: u64,
    sequence: u64,
    control: Delivery,
    delivered: mpsc::UnboundedReceiver<u64>,
}

impl Ping {
    fn register(control: Delivery) -> Self {
        let client = NEXT_CLIENT.fetch_add(1, Ordering::Relaxed);
        let (sender, delivered) = mpsc::unbounded_channel();
        WAITERS
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .insert(client, sender);
        Self {
            client,
            sequence: 0,
            control,
            delivered,
        }
    }
}

impl Drop for Ping {
    fn drop(&mut self) {
        WAITERS
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .remove(&self.client);
    }
}

impl Client for Ping {
    fn call(&mut self) -> CallFuture<'_> {
        Box::pin(async move {
            self.sequence += 1;
            let sequence = self.sequence;
            match &self.control {
                Delivery::Event(app) => match app
                    .emit(S10Ping {
                        client: self.client,
                        sequence,
                    })
                    .await
                {
                    Ok(()) => {}
                    Err(error) if error.reject() == Some(Reject::Busy) => {
                        return Ok(Outcome::Rejected);
                    }
                    Err(error) => return Err(format!("emit {sequence}: {error:?}")),
                },
                Delivery::Channel(control) => control
                    .send((self.client, sequence))
                    .await
                    .map_err(|_| "control consumer stopped".to_string())?,
            }
            let received = tokio::time::timeout(IO_LIMIT, self.delivered.recv())
                .await
                .map_err(|_| format!("delivery {sequence} timed out"))?
                .ok_or("delivery channel closed")?;
            if received != sequence {
                return Err(format!("delivery {sequence} mismatched, got {received}"));
            }
            Ok(Outcome::Accepted)
        })
    }
}
