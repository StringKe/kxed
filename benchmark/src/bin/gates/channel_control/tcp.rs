use super::message;
use bytes::Bytes;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, OwnedSemaphorePermit, Semaphore};

struct Pending {
    expected: Bytes,
    started: Instant,
    _permit: OwnedSemaphorePermit,
}

pub(super) async fn run(
    bytes: usize,
    window: usize,
    duration: Duration,
) -> Result<Vec<u64>, String> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|error| error.to_string())?;
    let client = TcpStream::connect(listener.local_addr().map_err(|error| error.to_string())?)
        .await
        .map_err(|error| error.to_string())?;
    let (server, _) = listener.accept().await.map_err(|error| error.to_string())?;
    client
        .set_nodelay(true)
        .map_err(|error| error.to_string())?;
    server
        .set_nodelay(true)
        .map_err(|error| error.to_string())?;
    let echo = tokio::spawn(async move {
        let (mut read, mut write) = server.into_split();
        tokio::io::copy(&mut read, &mut write).await
    });
    let (mut read, mut write) = client.into_split();
    let slots = Arc::new(Semaphore::new(window));
    let (send, mut receive) = mpsc::channel::<Pending>(window);
    let started = Instant::now();
    let writer = async move {
        let mut sequence = 0;
        while started.elapsed() < duration {
            let permit = slots
                .clone()
                .acquire_owned()
                .await
                .map_err(|error| error.to_string())?;
            let expected = message(sequence, bytes);
            let pending = Pending {
                expected: expected.clone(),
                started: Instant::now(),
                _permit: permit,
            };
            send.send(pending)
                .await
                .map_err(|error| error.to_string())?;
            write
                .write_all(&expected)
                .await
                .map_err(|error| error.to_string())?;
            sequence += 1;
        }
        write.shutdown().await.map_err(|error| error.to_string())
    };
    let reader = async move {
        let mut buffer = vec![0; bytes];
        let mut latencies = Vec::new();
        while let Some(pending) = receive.recv().await {
            tokio::time::timeout(Duration::from_secs(2), read.read_exact(&mut buffer))
                .await
                .map_err(|_| "raw TCP reply exceeded 2s")?
                .map_err(|error| error.to_string())?;
            if buffer.as_slice() != pending.expected.as_ref() {
                return Err("raw TCP response mismatch".to_owned());
            }
            latencies.push(pending.started.elapsed().as_micros() as u64);
        }
        Ok(latencies)
    };
    let result = tokio::try_join!(writer, reader).map(|(_, latencies)| latencies);
    echo.await
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())?;
    result
}
