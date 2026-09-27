#![cfg(unix)]

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

const BIND_ATTEMPTS: usize = 3;
const STARTUP: Duration = Duration::from_secs(30);
const SHUTDOWN: Duration = Duration::from_secs(20);

struct SmokeProcess {
    child: Child,
    log: PathBuf,
}

impl Drop for SmokeProcess {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
        if std::thread::panicking() {
            let output = std::fs::read_to_string(&self.log).unwrap_or_default();
            eprintln!("kxed-smoke output:\n{output}");
        }
    }
}

#[test]
fn the_binary_serves_its_route_and_probes_then_exits_zero_on_sigterm() {
    let workdir = tempfile::tempdir().expect("temporary working directory");
    let (mut process, http) = start_ready(workdir.path());
    assert_eq!(
        get(http, "/healthz").expect("GET /healthz"),
        (200, b"ok".to_vec())
    );
    assert_eq!(
        get(http, "/hi").expect("GET /hi"),
        (200, b"hello-kxed".to_vec())
    );
    assert_eq!(get(http, "/missing").expect("GET /missing").0, 404);

    let pid = process.child.id().to_string();
    let signalled = Command::new("kill")
        .args(["-TERM", &pid])
        .status()
        .expect("run kill");
    assert!(signalled.success(), "kill -TERM {pid} returned {signalled}");
    let status = wait_for_exit(&mut process.child);
    assert!(
        status.success(),
        "kxed-smoke exited with {status} after SIGTERM"
    );
}

fn spawn(workdir: PathBuf, http: SocketAddr) -> SmokeProcess {
    let log = workdir.join("process.log");
    let stdout = std::fs::File::create(&log).expect("create process log");
    let stderr = stdout.try_clone().expect("share process log");
    let child = Command::new(env!("CARGO_BIN_EXE_kxed-smoke"))
        .current_dir(&workdir)
        .env_clear()
        .env("KXED__SERVER__HTTP__BIND", http.to_string())
        .env("KXED__SERVER__TCP__BIND", "127.0.0.1:0")
        .env("KXED__SERVER__UDP__BIND", "127.0.0.1:0")
        .env("KXED__FABRIC__CLUSTER__BIND", "127.0.0.1:0")
        .env("KXED__FABRIC__GOSSIP__BIND", "127.0.0.1:0")
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::from(stderr))
        .spawn()
        .expect("spawn kxed-smoke");
    SmokeProcess { child, log }
}

#[test]
fn a_foreign_listener_on_the_chosen_port_is_not_taken_as_readiness() {
    let workdir = tempfile::tempdir().expect("temporary working directory");
    let foreign = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind foreign listener");
    let http = foreign.local_addr().expect("foreign listener address");
    std::thread::spawn(move || {
        for mut stream in foreign.incoming().flatten() {
            let mut request = [0_u8; 1024];
            let _ = stream.read(&mut request);
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nready",
            );
        }
    });
    let mut process = spawn(workdir.path().to_path_buf(), http);

    let startup = wait_until_ready(&mut process.child, http);

    assert!(!matches!(startup, Startup::Ready), "{startup:?}");
}

#[derive(Debug)]
enum Startup {
    Ready,
    Exited(ExitStatus),
    Foreign,
}

/// `App::run` 不向进程外报告实际端口，只能预选空闲端口交给子进程；释放到子进程 bind 之间
/// 并行测试可能占走它，这时换一个端口重启，其他启动失败照常报错。
fn start_ready(workdir: &Path) -> (SmokeProcess, SocketAddr) {
    for _ in 0..BIND_ATTEMPTS {
        let http = reserve_port();
        let mut process = spawn(workdir.to_path_buf(), http);
        match wait_until_ready(&mut process.child, http) {
            Startup::Ready => return (process, http),
            Startup::Foreign => continue,
            Startup::Exited(_) if lost_port_race(&process.log) => continue,
            Startup::Exited(status) => panic!("kxed-smoke exited before readiness with {status}"),
        }
    }
    panic!("kxed-smoke lost the HTTP port race {BIND_ATTEMPTS} times");
}

fn reserve_port() -> SocketAddr {
    TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .and_then(|listener| listener.local_addr())
        .expect("reserve an ephemeral HTTP port")
}

fn lost_port_race(log: &Path) -> bool {
    std::fs::read_to_string(log).is_ok_and(|output| output.contains("Address already in use"))
}

/// 端口可能已被别的进程占走而子进程还没因 bind 失败退出，所以 ready 必须由子进程自己的 pid 确认。
fn wait_until_ready(child: &mut Child, http: SocketAddr) -> Startup {
    let deadline = Instant::now() + STARTUP;
    loop {
        if let Some(status) = child.try_wait().expect("poll kxed-smoke") {
            return Startup::Exited(status);
        }
        let probe = get(http, "/readyz");
        if matches!(&probe, Ok((200, _))) {
            let own_pid = child.id().to_string().into_bytes();
            if !matches!(get(http, "/pid"), Ok((200, pid)) if pid == own_pid) {
                return Startup::Foreign;
            }
            assert_eq!(probe.expect("readiness probe").1, b"ready");
            return Startup::Ready;
        }
        assert!(
            Instant::now() < deadline,
            "kxed-smoke not ready within {STARTUP:?}: {probe:?}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn wait_for_exit(child: &mut Child) -> ExitStatus {
    let deadline = Instant::now() + SHUTDOWN;
    loop {
        if let Some(status) = child.try_wait().expect("poll kxed-smoke") {
            return status;
        }
        assert!(
            Instant::now() < deadline,
            "kxed-smoke did not exit within {SHUTDOWN:?} after SIGTERM"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn get(addr: SocketAddr, path: &str) -> std::io::Result<(u16, Vec<u8>)> {
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(1))?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"
    )?;
    let mut response = Vec::new();
    stream.read_to_end(&mut response)?;
    let invalid = |message: &str| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("{path}: {message}"),
        )
    };
    let split = response
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or_else(|| invalid("response has no header terminator"))?;
    let head = std::str::from_utf8(&response[..split])
        .map_err(|_| invalid("response header is not UTF-8"))?;
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .ok_or_else(|| invalid("malformed status line"))?;
    Ok((status, response[split + 4..].to_vec()))
}
