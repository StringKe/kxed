//! 就绪的 kxed-smoke 服务进程，以及经业务端口读写 `Settle` 与 ledger 计数的 HTTP 请求。

use crate::support::{until, Running, Workdir, POLL};
use kxed::app::AddrFile;
use kxed::serde_json::{self, Value};
use kxed::testing::EVENT_LIMIT;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

/// 地址文件写出后才返回；`stop` 发 SIGTERM 并要求以 0 退出。
pub struct Service {
    pub process: Running,
    pub addrs: AddrFile,
}

impl Service {
    pub fn start(work: &Workdir, args: &[&str], env: &[(&str, &str)]) -> Self {
        match std::fs::remove_file(work.addr_file()) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                panic!("remove stale address file: {error}")
            }
            _ => {}
        }
        let mut process = Running::spawn(work, args, env);
        let deadline = Instant::now() + EVENT_LIMIT;
        let addrs = loop {
            if let Some(status) = process.child.try_wait().expect("poll kxed-smoke") {
                panic!("kxed-smoke exited before readiness with {status}");
            }
            if let Ok(addrs) = AddrFile::read(&work.addr_file()) {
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

    fn post(&self, path: &str, expected: u16) -> String {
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

    pub fn settled(&self) -> u64 {
        let (status, body) =
            request(self.addrs.http, "GET", "/smoke/ledger").expect("GET /smoke/ledger");
        assert_eq!(status, 200, "{body}");
        let ledger: Value = serde_json::from_str(&body).expect("ledger is JSON");
        ledger["settled"].as_u64().expect("settled count")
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

pub fn request(addr: SocketAddr, method: &str, path: &str) -> std::io::Result<(u16, String)> {
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(1))?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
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

/// 一个当前没有进程监听的本机地址。
pub fn closed_port() -> SocketAddr {
    let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind a port");
    listener.local_addr().expect("local address")
}
