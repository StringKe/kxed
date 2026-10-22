//! 就绪的 kxed-smoke 服务进程，以及经业务端口读写 `Settle` 与 ledger 计数的 HTTP 请求。

use crate::support::{until, Running, Workdir, POLL};
use kxed::app::AddrFile;
use kxed::serde_json::{self, Value};
use kxed::testing::EVENT_LIMIT;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Instant;

/// 地址文件写出后才返回；`stop` 发 SIGTERM 并要求以 0 退出。
pub struct Service {
    pub process: Running,
    pub addrs: AddrFile,
}

impl Service {
    pub fn start(work: &Workdir, args: &[&str], env: &[(&str, &str)]) -> Self {
        Self::start_at(work, &work.addr_file(), args, env)
    }

    /// 同一工作目录里的第二个服务进程：共用 Task 存储，地址文件另放一处。
    pub fn start_at(work: &Workdir, addr_file: &Path, args: &[&str], env: &[(&str, &str)]) -> Self {
        match std::fs::remove_file(addr_file) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                panic!("remove stale address file: {error}")
            }
            _ => {}
        }
        let addr_env = addr_file.display().to_string();
        let mut env = env.to_vec();
        env.push(("KXED__SERVER__ADDR_FILE", addr_env.as_str()));
        let mut process = Running::spawn(work, args, &env);
        let deadline = Instant::now() + EVENT_LIMIT;
        let addrs = loop {
            if let Some(status) = process.child.try_wait().expect("poll kxed-smoke") {
                panic!("kxed-smoke exited before readiness with {status}");
            }
            if let Ok(addrs) = AddrFile::read(addr_file) {
                break addrs;
            }
            assert!(
                Instant::now() < deadline,
                "no address file within {EVENT_LIMIT:?}"
            );
            std::thread::sleep(POLL);
        };
        assert_eq!(addrs.pid, process.child.id());
        Self { process, addrs }
    }

    /// 业务路由的 JSON 应答（状态码必须是 200）。
    pub fn get_json(&self, path: &str) -> Value {
        let (status, body) = request(self.addrs.http, "GET", path).expect(path);
        assert_eq!(status, 200, "GET {path}: {body}");
        serde_json::from_str(&body).unwrap_or_else(|error| panic!("{path}: {error}: {body}"))
    }

    pub fn post(&self, path: &str, expected: u16) -> String {
        let (status, body) = request(self.addrs.http, "POST", path).expect(path);
        assert_eq!(status, expected, "POST {path}: {body}");
        body
    }

    fn task_id(body: &str) -> String {
        let accepted: Value = serde_json::from_str(body).expect("accepted body is JSON");
        accepted["task_id"].as_str().expect("task_id").to_owned()
    }

    /// 立即提交一次 `Settle`，返回 Task id。
    pub fn settle(&self, order: u64) -> String {
        Self::task_id(&self.post(&format!("/smoke/settle/{order}"), 202))
    }

    /// 立即提交一次 `Refund`，返回 Task id。
    pub fn refund(&self, order: u64) -> String {
        Self::task_id(&self.post(&format!("/smoke/refund/{order}"), 202))
    }

    /// 延后 1 小时提交，Task 停在 `Scheduled`。
    pub fn settle_later(&self, order: u64) -> String {
        Self::task_id(&self.post(&format!("/smoke/settle/{order}/later"), 202))
    }

    /// 关闭时 `Settle` 直接进死信。
    pub fn set_ledger(&self, open: bool) {
        let state = if open { "open" } else { "closed" };
        self.post(&format!("/smoke/ledger/{state}"), 204);
    }

    /// 立即提交一次 `reminders` 队列里的 `Remind`，返回 Task id。
    pub fn remind(&self, order: u64) -> String {
        Self::task_id(&self.post(&format!("/smoke/remind/{order}"), 202))
    }

    fn ledger(&self, field: &str) -> u64 {
        let (status, body) =
            request(self.addrs.http, "GET", "/smoke/ledger").expect("GET /smoke/ledger");
        assert_eq!(status, 200, "{body}");
        let ledger: Value = serde_json::from_str(&body).expect("ledger is JSON");
        ledger[field].as_u64().expect("ledger count")
    }

    pub fn settled(&self) -> u64 {
        self.ledger("settled")
    }

    pub fn reminded(&self) -> u64 {
        self.ledger("reminded")
    }

    /// 业务路由的状态码。
    pub fn status(&self, path: &str) -> u16 {
        request(self.addrs.http, "GET", path).expect(path).0
    }

    /// 等到服务进程执行过 `expected` 次 `Settle`。
    pub fn wait_settled(&self, expected: u64) {
        until(&format!("settled reaches {expected}"), || {
            self.settled() == expected
        });
    }

    pub fn stop(mut self) {
        self.process.signal("-TERM");
        let status = self.process.wait();
        assert!(
            status.success(),
            "kxed-smoke exited with {status} after SIGTERM"
        );
    }
}

/// 连接与读取都只以 `EVENT_LIMIT` 作守护上限：主机负载高时提交会在存储上排队，短期限会把它报成用例失败。
pub fn request(addr: SocketAddr, method: &str, path: &str) -> std::io::Result<(u16, String)> {
    let mut stream = TcpStream::connect_timeout(&addr, EVENT_LIMIT)?;
    stream.set_read_timeout(Some(EVENT_LIMIT))?;
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    )?;
    let mut response = Vec::new();
    stream.read_to_end(&mut response)?;
    let text = String::from_utf8_lossy(&response).into_owned();
    let invalid = |message: &str| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("{path}: {message}"),
        )
    };
    let (head, body) = text
        .split_once("\r\n\r\n")
        .ok_or_else(|| invalid("response has no header terminator"))?;
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .ok_or_else(|| invalid("malformed status line"))?;
    Ok((status, body.to_owned()))
}

/// 一个接受连接后立即关闭的本机端口：对它的请求读不到应答。端口在本值存活期间一直占着，
/// 并发的用例拿不到它，不会出现「释放后被另一个服务绑走」的结局。
pub struct DeadEnd {
    addr: SocketAddr,
    stopped: Arc<AtomicBool>,
    accepting: Option<JoinHandle<()>>,
}

impl DeadEnd {
    pub fn listen() -> Self {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind a port");
        let addr = listener.local_addr().expect("local address");
        let stopped = Arc::new(AtomicBool::new(false));
        let stop = stopped.clone();
        let accepting = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if stop.load(Ordering::Acquire) {
                    break;
                }
                drop(stream);
            }
        });
        Self {
            addr,
            stopped,
            accepting: Some(accepting),
        }
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }
}

impl Drop for DeadEnd {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        // 接受线程停在 accept 上，连一次让它看到停止标记。
        let _ = TcpStream::connect(self.addr);
        if let Some(accepting) = self.accepting.take() {
            let _ = accepting.join();
        }
    }
}
