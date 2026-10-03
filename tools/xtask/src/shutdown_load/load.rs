use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// 一次 HTTP 交换的结局。`Unreachable` 与 `NoResponse` 都没有收到任何响应字节，
/// `Truncated` 是响应已经开始却没有完整结束，后者在任何阶段都不被停机合同允许。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Outcome {
    Status(u16),
    Unreachable,
    NoResponse,
    Truncated,
}

pub struct Reply {
    pub outcome: Outcome,
    pub body: Vec<u8>,
}

pub struct Sample {
    pub start: Instant,
    pub end: Instant,
    pub outcome: Outcome,
}

pub fn exchange(port: u16, method: &str, path: &str, bearer: Option<&str>) -> Reply {
    let failed = |outcome| Reply {
        outcome,
        body: Vec::new(),
    };
    let address = SocketAddr::from(([127, 0, 0, 1], port));
    let Ok(mut stream) = TcpStream::connect_timeout(&address, Duration::from_secs(1)) else {
        return failed(Outcome::Unreachable);
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let authorization = bearer
        .map(|token| format!("Authorization: Bearer {token}\r\n"))
        .unwrap_or_default();
    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n{authorization}\r\n"
    );
    if stream.write_all(request.as_bytes()).is_err() {
        return failed(Outcome::NoResponse);
    }
    let mut raw = Vec::new();
    let read = stream.read_to_end(&mut raw);
    if raw.is_empty() {
        return failed(Outcome::NoResponse);
    }
    match (read, complete(&raw)) {
        (Ok(_), Some((status, body))) => Reply {
            outcome: Outcome::Status(status),
            body,
        },
        _ => failed(Outcome::Truncated),
    }
}

fn complete(raw: &[u8]) -> Option<(u16, Vec<u8>)> {
    let split = raw.windows(4).position(|window| window == b"\r\n\r\n")?;
    let head = std::str::from_utf8(&raw[..split])
        .ok()?
        .to_ascii_lowercase();
    let status = head.split_whitespace().nth(1)?.parse().ok()?;
    let body = &raw[split + 4..];
    let length = head
        .lines()
        .find_map(|line| line.strip_prefix("content-length:"))
        .map(|value| value.trim().parse::<usize>());
    match length {
        Some(Ok(length)) if body.len() == length => Some((status, body.to_vec())),
        Some(_) => None,
        None if head.contains("transfer-encoding: chunked") => body
            .ends_with(b"0\r\n\r\n")
            .then(|| (status, body.to_vec())),
        None => Some((status, body.to_vec())),
    }
}

/// 进程内的「负载均衡器」：线程按轮转向端点池里的进程发 `GET /`，池由调用方增删，模拟 endpoint 摘除与加回。
pub struct Load {
    pool: Arc<Mutex<Vec<u16>>>,
    stop: Arc<AtomicBool>,
    threads: Vec<JoinHandle<Vec<Sample>>>,
}

impl Load {
    pub fn start(ports: &[u16], threads: usize, pace: Duration) -> Self {
        let pool = Arc::new(Mutex::new(ports.to_vec()));
        let stop = Arc::new(AtomicBool::new(false));
        let threads = (0..threads)
            .map(|offset| {
                let pool = pool.clone();
                let stop = stop.clone();
                std::thread::spawn(move || drive(&pool, &stop, offset, pace))
            })
            .collect();
        Self {
            pool,
            stop,
            threads,
        }
    }

    pub fn remove(&self, port: u16) {
        self.pool
            .lock()
            .expect("load pool")
            .retain(|other| *other != port);
    }

    pub fn add(&self, port: u16) {
        self.pool.lock().expect("load pool").push(port);
    }

    pub fn finish(mut self) -> Vec<Sample> {
        self.stop.store(true, Ordering::Release);
        let mut samples: Vec<Sample> = std::mem::take(&mut self.threads)
            .into_iter()
            .flat_map(|thread| thread.join().expect("load thread panicked"))
            .collect();
        samples.sort_by_key(|sample| sample.start);
        samples
    }
}

impl Drop for Load {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

fn drive(
    pool: &Mutex<Vec<u16>>,
    stop: &AtomicBool,
    mut turn: usize,
    pace: Duration,
) -> Vec<Sample> {
    let mut samples = Vec::new();
    while !stop.load(Ordering::Acquire) {
        let port = {
            let pool = pool.lock().expect("load pool");
            (!pool.is_empty()).then(|| pool[turn % pool.len()])
        };
        turn += 1;
        if let Some(port) = port {
            let start = Instant::now();
            let outcome = exchange(port, "GET", "/plugins", None).outcome;
            samples.push(Sample {
                start,
                end: Instant::now(),
                outcome,
            });
        }
        std::thread::sleep(pace);
    }
    samples
}

/// 相邻两次成功响应之间的最长间隔，用来报告负载看到的服务空窗。
pub fn longest_gap(samples: &[Sample]) -> Duration {
    let mut ends: Vec<Instant> = samples
        .iter()
        .filter(|sample| sample.outcome == Outcome::Status(200))
        .map(|sample| sample.end)
        .collect();
    ends.sort();
    ends.windows(2)
        .map(|pair| pair[1] - pair[0])
        .max()
        .unwrap_or_default()
}

pub type Counts = std::collections::BTreeMap<Outcome, usize>;

pub fn tally<'a>(samples: impl Iterator<Item = &'a Sample>) -> Counts {
    let mut counts = Counts::new();
    for sample in samples {
        *counts.entry(sample.outcome).or_insert(0) += 1;
    }
    counts
}

#[cfg(test)]
mod tests {
    use super::{exchange, Outcome};
    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn serve_once(response: &'static [u8]) -> u16 {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 1024];
            let _ = stream.read(&mut request);
            let _ = stream.write_all(response);
        });
        port
    }

    #[test]
    fn a_complete_response_is_a_status_with_its_body() {
        let port = serve_once(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 4\r\n\r\nbusy");
        let reply = exchange(port, "GET", "/", None);
        assert_eq!(reply.outcome, Outcome::Status(503));
        assert_eq!(reply.body, b"busy");
    }

    #[test]
    fn a_response_cut_before_its_content_length_is_truncated() {
        let port = serve_once(b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nshort");
        assert_eq!(exchange(port, "GET", "/", None).outcome, Outcome::Truncated);
    }

    #[test]
    fn a_connection_closed_without_bytes_is_no_response() {
        let port = serve_once(b"");
        assert_eq!(
            exchange(port, "GET", "/", None).outcome,
            Outcome::NoResponse
        );
    }

    #[test]
    fn a_closed_port_is_unreachable() {
        let port = TcpListener::bind(("127.0.0.1", 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        assert_eq!(
            exchange(port, "GET", "/", None).outcome,
            Outcome::Unreachable
        );
    }
}
