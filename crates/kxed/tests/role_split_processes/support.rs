use kxed::app::AddrFile;
pub(crate) use kxed_core::testing::EVENT_LIMIT;
use std::fs::OpenOptions;
use std::io::Write as _;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub(crate) const ADDR_FILE_ENV: &str = "KXED_TEST_ROLE_SPLIT_ADDR_FILE";
/// 跨越至少一个 1 秒 Cron 边界与多轮 50ms 存储轮询的静默观察窗口。
pub(crate) const QUIET_WINDOW: Duration = Duration::from_millis(1_800);
/// 覆盖多轮 20ms Outbox Relay 轮询周期的暂停观察窗口。
#[allow(dead_code)]
pub(crate) const SHORT_QUIET_WINDOW: Duration = Duration::from_millis(260);
pub(crate) const POLL_INTERVAL: Duration = Duration::from_millis(25);

/// 子服务进程守卫：析构时 SIGKILL 子进程并回收退出状态，防止断言失败遗留孤儿进程。
pub(crate) struct ProcessGuard {
    child: Option<Child>,
    name: String,
    log_path: PathBuf,
    addrs: AddrFile,
}

impl ProcessGuard {
    pub(crate) fn pid(&self) -> u32 {
        self.addrs.pid
    }

    pub(crate) fn http(&self) -> SocketAddr {
        self.addrs.http
    }

    pub(crate) fn management(&self) -> Option<SocketAddr> {
        self.addrs.management
    }

    #[allow(dead_code)]
    pub(crate) fn mesh(&self) -> Option<SocketAddr> {
        self.addrs.mesh
    }

    pub(crate) fn read_log(&self) -> String {
        std::fs::read_to_string(&self.log_path).unwrap_or_default()
    }

    /// 发送 SIGKILL 强杀子进程并立即回收，模拟节点进程突发崩溃。
    #[allow(dead_code)]
    pub(crate) fn kill_immediately(mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    /// 发送 SIGTERM 并等待子进程在 `EVENT_LIMIT` 内优雅退出，验证退出码为 0。
    pub(crate) async fn stop_gracefully(mut self) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        send_sigterm(&child);
        let status = tokio::time::timeout(EVENT_LIMIT, async {
            loop {
                if let Some(status) = child.try_wait().expect("poll child status") {
                    return status;
                }
                tokio::time::sleep(POLL_INTERVAL).await;
            }
        })
        .await
        .unwrap_or_else(|_| {
            let _ = child.kill();
            let _ = child.wait();
            panic!(
                "process `{}` did not exit after SIGTERM;\nlog:\n{}",
                self.name,
                self.read_log()
            );
        });
        assert!(
            status.success(),
            "process `{}` exited with {status} after SIGTERM;\nlog:\n{}",
            self.name,
            self.read_log()
        );
    }
}

impl Drop for ProcessGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[cfg(unix)]
fn send_sigterm(child: &Child) {
    let pid = child.id().to_string();
    let status = Command::new("kill")
        .args(["-TERM", &pid])
        .status()
        .expect("invoke kill -TERM");
    assert!(status.success(), "kill -TERM {pid} exited with {status}");
}

#[cfg(not(unix))]
fn send_sigterm(child: &Child) {
    let _ = child.id();
}

/// 以当前测试 binary 拉起真实 OS 子进程并等待 `server.addr_file` 写出，证明进程已就绪。
pub(crate) async fn spawn_service_process(
    test_entry: &str,
    name: &str,
    dir: &Path,
    envs: &[(&str, String)],
) -> ProcessGuard {
    let addr_file = dir.join(format!("{name}.addr.json"));
    let _ = std::fs::remove_file(&addr_file);
    let log_path = dir.join(format!("{name}.log"));
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .expect("open child log");

    let mut cmd = Command::new(std::env::current_exe().expect("current test exe"));
    cmd.args(["--exact", test_entry, "--ignored", "--nocapture"])
        .env(ADDR_FILE_ENV, &addr_file)
        .stdin(Stdio::null())
        .stdout(log.try_clone().expect("clone log fd"))
        .stderr(log);
    for (key, value) in envs {
        cmd.env(key, value);
    }

    let mut child = cmd.spawn().expect("spawn child process");
    let addrs = tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            if let Some(status) = child.try_wait().expect("try_wait child") {
                let text = std::fs::read_to_string(&log_path).unwrap_or_default();
                panic!("process `{name}` exited early with {status};\nlog:\n{text}");
            }
            if let Ok(addrs) = AddrFile::read(&addr_file) {
                return addrs;
            }
            tokio::time::sleep(POLL_INTERVAL).await;
        }
    })
    .await
    .unwrap_or_else(|_| {
        let _ = child.kill();
        let _ = child.wait();
        let text = std::fs::read_to_string(&log_path).unwrap_or_default();
        panic!("process `{name}` timed out waiting for addr_file;\nlog:\n{text}");
    });

    ProcessGuard {
        child: Some(child),
        name: name.to_owned(),
        log_path,
        addrs,
    }
}

/// 运行一次性子进程（如 `config check` 或预期启动拒绝），返回真实 OS 退出码及输出。
pub(crate) async fn run_child_exit_code(
    test_entry: &str,
    envs: &[(&str, String)],
) -> (Option<i32>, String, String) {
    let entry = test_entry.to_owned();
    let owned_envs: Vec<(String, String)> = envs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), v.clone()))
        .collect();
    let output = tokio::time::timeout(
        EVENT_LIMIT,
        tokio::task::spawn_blocking(move || {
            let mut cmd = Command::new(std::env::current_exe().expect("current test exe"));
            cmd.args(["--exact", &entry, "--ignored", "--nocapture"])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            for (key, value) in &owned_envs {
                cmd.env(key, value);
            }
            cmd.output().expect("run child process")
        }),
    )
    .await
    .expect("child exit check timed out")
    .expect("join child exit task");
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

pub(crate) fn sqlite_url(path: &Path) -> String {
    format!("sqlite://{}?mode=rwc", path.display())
}

pub(crate) fn append_event(path: &Path, line: &str) {
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .expect("open shared event log");
    let formatted = format!("{line}\n");
    file.write_all(formatted.as_bytes())
        .expect("append shared event log");
}

pub(crate) fn read_events(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

pub(crate) async fn wait_until<F: Fn() -> bool>(what: &str, check: F) {
    tokio::time::timeout(EVENT_LIMIT, async {
        while !check() {
            tokio::time::sleep(POLL_INTERVAL).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for: {what}"));
}

#[allow(dead_code)]
pub(crate) struct HttpResponse {
    pub(crate) status: u16,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) body: String,
}

impl HttpResponse {
    #[allow(dead_code)]
    pub(crate) fn set_cookie(&self, name: &str) -> Option<String> {
        let prefix = format!("{name}=");
        self.headers.iter().find_map(|(k, v)| {
            if !k.eq_ignore_ascii_case("set-cookie") {
                return None;
            }
            let pair = v.split(';').next()?.trim();
            pair.starts_with(&prefix).then(|| pair.to_owned())
        })
    }
}

pub(crate) async fn http_request(
    addr: SocketAddr,
    method: &str,
    path: &str,
    body: Option<&str>,
    cookie: Option<&str>,
) -> HttpResponse {
    let mut stream = tokio::net::TcpStream::connect(addr)
        .await
        .unwrap_or_else(|err| panic!("connect {addr} for {method} {path}: {err}"));
    let payload = body.unwrap_or_default();
    let cookie_header = cookie
        .map(|value| format!("Cookie: {value}\r\n"))
        .unwrap_or_default();
    let content_headers = if body.is_some() {
        format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            payload.len()
        )
    } else {
        String::new()
    };
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n{cookie_header}{content_headers}\r\n{payload}"
    );
    stream.write_all(req.as_bytes()).await.expect("write http");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.expect("read http");
    let text = String::from_utf8_lossy(&raw);
    let (head, resp_body) = text
        .split_once("\r\n\r\n")
        .unwrap_or_else(|| panic!("malformed http response: {text}"));
    let mut lines = head.lines();
    let status = lines
        .next()
        .expect("status line")
        .split_whitespace()
        .nth(1)
        .expect("status code")
        .parse::<u16>()
        .expect("numeric status");
    let headers = lines
        .filter_map(|line| {
            let (k, v) = line.split_once(':')?;
            Some((k.trim().to_owned(), v.trim().to_owned()))
        })
        .collect();
    HttpResponse {
        status,
        headers,
        body: resp_body.to_owned(),
    }
}

/// 读取 Prometheus 文本中指定指标名且包含给定标签子串的全部样本总和。
pub(crate) fn metric_sum(metrics_text: &str, metric_prefix: &str, label_filter: &str) -> u64 {
    metrics_text
        .lines()
        .filter(|line| line.starts_with(metric_prefix) && line.contains(label_filter))
        .filter_map(|line| line.rsplit_once(' ')?.1.trim().parse::<f64>().ok())
        .map(|v| v as u64)
        .sum()
}
