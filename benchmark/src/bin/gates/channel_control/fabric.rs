use super::message;
use futures_util::{stream::FuturesUnordered, StreamExt};
use kxed_runtime::fabric::{tcp_pair, AskError, Dest, EchoHandler, FabricHandle};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(super) async fn run(
    bytes: usize,
    window: usize,
    duration: Duration,
) -> Result<(Vec<u64>, u64), String> {
    let (source, destination) = tcp_pair(Arc::new(EchoHandler), Arc::new(EchoHandler))
        .await
        .map_err(|error| error.to_string())?;
    let result = exercise(
        &source,
        Dest::Node(destination.local_id()),
        bytes,
        window,
        duration,
    )
    .await;
    source.shutdown().await;
    destination.shutdown().await;
    result
}

async fn exercise(
    source: &FabricHandle,
    destination: Dest,
    bytes: usize,
    window: usize,
    duration: Duration,
) -> Result<(Vec<u64>, u64), String> {
    let mut pending = FuturesUnordered::new();
    let started = Instant::now();
    let mut sequence = 0;
    let mut busy = 0;
    let mut latencies = Vec::new();
    loop {
        while pending.len() < window && started.elapsed() < duration {
            let payload = message(sequence, bytes);
            let destination = destination.clone();
            pending.push(async move {
                let sent = Instant::now();
                let result = source
                    .ask(destination, 40, payload.clone(), Duration::from_secs(2))
                    .await;
                (sent.elapsed().as_micros() as u64, payload, result)
            });
            sequence += 1;
        }
        let Some((elapsed, expected, result)) = pending.next().await else {
            break;
        };
        match result {
            Ok(actual) if actual == expected => latencies.push(elapsed),
            Ok(_) => return Err("Fabric response mismatch".into()),
            Err(AskError::Busy | AskError::Overloaded) => {
                busy += 1;
                tokio::task::yield_now().await;
            }
            Err(error) => return Err(format!("Fabric channel failed: {error:?}")),
        }
    }
    Ok((latencies, busy))
}
