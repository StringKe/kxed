//! 两个真实进程：网关关闭执行资格，报价只能在 worker 上执行；业务错误跨进程原样返回、不重发，
//! worker 缺席时网关得到 `NotExecuted` 的 `dispatch_no_executor`，按 `QUOTE_RETRY` 重发到上限。
#![cfg(unix)]

use kxed::serde_json::Value;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const WAIT: Duration = kxed::testing::EVENT_LIMIT;

struct Node {
    child: Child,
    http: SocketAddr,
    log: std::path::PathBuf,
}

impl Drop for Node {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if std::thread::panicking() {
            let output = std::fs::read_to_string(&self.log).unwrap_or_default();
            eprintln!("{} output:\n{output}", self.log.display());
        }
    }
}

fn free_port() -> SocketAddr {
    TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .and_then(|listener| listener.local_addr())
        .expect("reserve a local port")
}

/// HTTP 绑 `:0` 再从地址文件读回端口，避免与并行用例抢同一个预选端口；gossip 互为 seed，只能预先保留。
fn spawn(dir: &Path, name: &str, gossip: SocketAddr, seed: SocketAddr, executes: bool) -> Node {
    let log = dir.join(format!("{name}.log"));
    let addr_file = dir.join(format!("{name}.addr.json"));
    let stdout = std::fs::File::create(&log).expect("create process log");
    let stderr = stdout.try_clone().expect("share process log");
    let child = Command::new(env!("CARGO_BIN_EXE_kxed-result-dispatch"))
        .env_clear()
        .current_dir(dir)
        .env("KXED__SERVER__HTTP__BIND", "127.0.0.1:0")
        .env("KXED__SERVER__ADDR_FILE", &addr_file)
        .env("KXED__FABRIC__CLUSTER__BIND", "127.0.0.1:0")
        .env("KXED__FABRIC__GOSSIP__BIND", gossip.to_string())
        .env("KXED__FABRIC__SEEDS", seed.to_string())
        .env("KXED__FABRIC__PLACEMENT__QUORUM", "2")
        .env("KXED__TASKS__EXECUTION__ENABLED", executes.to_string())
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::from(stderr))
        .spawn()
        .expect("spawn kxed-result-dispatch");
    let mut node = Node {
        child,
        http: SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
        log,
    };
    let started = Instant::now();
    node.http = loop {
        if let Ok(addrs) = kxed::app::AddrFile::read(&addr_file) {
            break addrs.http;
        }
        if let Some(status) = node.child.try_wait().expect("poll process") {
            panic!("{} exited with {status}", node.log.display());
        }
        assert!(
            started.elapsed() < WAIT,
            "{name} wrote no address file within {WAIT:?}"
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    wait_until(&mut node, "/healthz", |status, _| status == 200);
    node
}

fn get(address: SocketAddr, path: &str) -> std::io::Result<(u16, Value)> {
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(1))?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n"
    )?;
    let mut response = String::new();
    stream.read_to_string(&mut response)?;
    let status = response
        .split(' ')
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap_or(0);
    let body = response.split_once("\r\n\r\n").map_or("", |(_, body)| body);
    Ok((
        status,
        kxed::serde_json::from_str(body).unwrap_or(Value::Null),
    ))
}

fn wait_until(node: &mut Node, path: &str, done: impl Fn(u16, &Value) -> bool) -> Value {
    let deadline = Instant::now() + WAIT;
    loop {
        if let Some(status) = node.child.try_wait().expect("poll process") {
            panic!("{} exited with {status}", node.log.display());
        }
        let last = get(node.http, path);
        if let Ok((status, body)) = &last {
            if done(*status, body) {
                return body.clone();
            }
        }
        assert!(
            Instant::now() < deadline,
            "{path} did not settle within {WAIT:?}: {last:?}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn the_gateway_runs_quotes_on_the_worker_and_reports_codes_without_one() {
    let dir = tempfile::tempdir().expect("temporary working directory");
    let (gateway_gossip, worker_gossip) = (free_port(), free_port());
    let mut gateway = spawn(dir.path(), "gateway", gateway_gossip, worker_gossip, false);

    let alone = get(gateway.http, "/quotes/apple/3").expect("quote without a worker");
    assert_eq!(
        (
            alone.0,
            &alone.1["error"],
            &alone.1["retry"],
            &alone.1["attempts"]
        ),
        (
            503,
            &"dispatch_no_executor".into(),
            &"not_executed".into(),
            &3.into()
        )
    );

    let worker = spawn(dir.path(), "worker", worker_gossip, gateway_gossip, true);
    let reply = wait_until(&mut gateway, "/quotes/apple/3", |status, _| status == 200);
    assert_eq!(reply["quote"]["total_cents"], 360);
    assert_eq!(reply["quote"]["executed_by"], worker.child.id());
    assert_eq!(reply["gateway_pid"], gateway.child.id());

    let unknown = get(gateway.http, "/quotes/durian/1").expect("unknown sku");
    assert_eq!(
        (
            unknown.0,
            &unknown.1["error"],
            &unknown.1["retry"],
            &unknown.1["attempts"]
        ),
        (404, &"unknown_sku".into(), &"settled".into(), &1.into())
    );

    drop(worker);
    let gone = wait_until(&mut gateway, "/quotes/apple/3", |_, body| {
        body["error"] == "dispatch_no_executor"
    });
    assert_eq!(
        (&gone["retry"], &gone["attempts"]),
        (&"not_executed".into(), &3.into())
    );
}
