use super::{Command, Outcome, Reply, PAYLOAD_BYTES, PORT_ENV};
use kxed_bench::{epoch_ms, percentile_us, resources, wait_until_epoch};
use std::collections::VecDeque;
use std::io::Write;
use std::net::SocketAddr;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

const REPLY_TIMEOUT: Duration = Duration::from_secs(2);

pub(super) async fn run() -> Result<(), String> {
    let host = kxed_bench::launch::bind_host()?;
    let port: u16 = std::env::var(PORT_ENV)
        .map_err(|_| format!("{PORT_ENV} is required"))?
        .parse()
        .map_err(|_| format!("{PORT_ENV} must be a port number"))?;
    let listener = TcpListener::bind((host, port))
        .await
        .map_err(|error| format!("bind echo server {host}:{port}: {error}"))?;
    let server = listener.local_addr().map_err(|error| error.to_string())?;
    let accept = tokio::spawn(serve(listener));
    send(&Reply::Ready {
        pid: std::process::id(),
        server,
    })?;
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    while let Some(line) = lines.next_line().await.map_err(|error| error.to_string())? {
        match kxed::serde_json::from_str(&line).map_err(|error| error.to_string())? {
            Command::Run {
                target,
                window,
                start_ms,
                duration_ms,
            } => {
                if !super::WINDOWS.contains(&window) || duration_ms == 0 {
                    return Err("unsupported network control run".into());
                }
                let outcome = drive(target, window, start_ms, duration_ms).await?;
                send(&Reply::Done(outcome))?;
            }
            Command::Stop => {
                accept.abort();
                return send(&Reply::Stopped);
            }
        }
    }
    Err("network control controller disconnected".into())
}

/// accept 出错即停止服务，对端随后连不上会让那一轮直接失败，而不是静默少算。
async fn serve(listener: TcpListener) {
    while let Ok((stream, _)) = listener.accept().await {
        tokio::spawn(async move {
            if stream.set_nodelay(true).is_err() {
                return;
            }
            let (mut read, mut write) = stream.into_split();
            let _ = tokio::io::copy(&mut read, &mut write).await;
        });
    }
}

/// 固定窗口的闭环 echo：窗口内最多 `window` 条在途，每收到一条回包才补发下一条。
async fn drive(
    target: SocketAddr,
    window: usize,
    start_ms: u64,
    duration_ms: u64,
) -> Result<Outcome, String> {
    let mut stream = TcpStream::connect(target)
        .await
        .map_err(|error| format!("connect {target}: {error}"))?;
    stream
        .set_nodelay(true)
        .map_err(|error| error.to_string())?;
    if epoch_ms() >= start_ms {
        return Err("network control worker missed its start barrier".into());
    }
    wait_until_epoch(start_ms).await;
    let duration = Duration::from_millis(duration_ms);
    let before = resources::capture()?;
    let started = Instant::now();
    let mut pending = VecDeque::with_capacity(window);
    let mut latencies = Vec::new();
    let mut sequence = 0u64;
    let mut reply = [0u8; PAYLOAD_BYTES];
    while pending.len() < window {
        stream
            .write_all(&message(sequence))
            .await
            .map_err(|error| error.to_string())?;
        pending.push_back((sequence, Instant::now()));
        sequence += 1;
    }
    while let Some((expected, sent)) = pending.pop_front() {
        tokio::time::timeout(REPLY_TIMEOUT, stream.read_exact(&mut reply))
            .await
            .map_err(|_| format!("echo reply from {target} exceeded 2s"))?
            .map_err(|error| error.to_string())?;
        if reply != message(expected) {
            return Err(format!(
                "echo reply from {target} does not match request {expected}"
            ));
        }
        latencies.push(sent.elapsed().as_micros() as u64);
        if started.elapsed() < duration {
            stream
                .write_all(&message(sequence))
                .await
                .map_err(|error| error.to_string())?;
            pending.push_back((sequence, Instant::now()));
            sequence += 1;
        }
    }
    let elapsed_seconds = started.elapsed().as_secs_f64();
    let after = resources::capture()?;
    stream.shutdown().await.map_err(|error| error.to_string())?;
    Ok(Outcome {
        pid: after.pid,
        target,
        round_trips: latencies.len() as u64,
        elapsed_seconds,
        p50_us: percentile_us(&mut latencies, 0.50),
        p99_us: percentile_us(&mut latencies, 0.99),
        cpu_seconds: (after.cpu_micros - before.cpu_micros) as f64 / 1_000_000.0,
    })
}

fn message(sequence: u64) -> [u8; PAYLOAD_BYTES] {
    let mut message = [0x5a; PAYLOAD_BYTES];
    message[..8].copy_from_slice(&sequence.to_le_bytes());
    message
}

fn send(reply: &Reply) -> Result<(), String> {
    let mut stdout = std::io::stdout().lock();
    kxed::serde_json::to_writer(&mut stdout, reply).map_err(|error| error.to_string())?;
    writeln!(stdout).map_err(|error| error.to_string())?;
    stdout.flush().map_err(|error| error.to_string())
}
