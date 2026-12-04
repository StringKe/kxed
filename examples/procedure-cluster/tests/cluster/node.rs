//! 每个节点是一次 `kxed-example-procedure-cluster` binary 启动，全部节点共用一个 SQLite Task 存储与同一个集群。
//! `Node` 在 Drop 里 SIGKILL 并回收子进程，用例 panic 时打印节点日志。

use kxed::app::AddrFile;
use kxed::plugins::auth::install_crypto_provider;
use kxed::plugins::auth::jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use kxed::serde_json::json;
use std::collections::{hash_map::RandomState, BTreeSet};
use std::hash::BuildHasher;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const JWT_SECRET: &str = "cHJvY2VkdXJlLWNsdXN0ZXItdGVzdC1zZWNyZXQtMzI=";

pub const WAIT: Duration = kxed::testing::EVENT_LIMIT;
const POLL: Duration = Duration::from_millis(100);

/// 租约取较短值，崩溃后的接管落在单个用例的期限内；各进程取值必须相同。
const ENV: &[(&str, &str)] = &[
    ("KXED__TASKS__STORAGE__LEASE_DURATION", "1500ms"),
    ("KXED__TASKS__STORAGE__POLL_INTERVAL", "100ms"),
    ("KXED__TASKS__CONTROL_TIMEOUT", "500ms"),
    ("KXED__RESIDENTS__PLACEMENT__LEASE_RENEW_INTERVAL", "100ms"),
    ("KXED__RESIDENTS__PLACEMENT__LEASE_DURATION", "500ms"),
    ("KXED__RESIDENTS__PLACEMENT__CLAIM_GRACE", "200ms"),
    ("KXED__RESIDENTS__PLACEMENT__RELEASE_TIMEOUT", "300ms"),
    ("KXED__RESIDENTS__CALL_TIMEOUT", "2s"),
    ("KXED__FABRIC__PLACEMENT__QUORUM", "2"),
];

pub fn until<T>(what: &str, mut probe: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + WAIT;
    loop {
        if let Some(value) = probe() {
            return value;
        }
        assert!(Instant::now() < deadline, "{what} within {WAIT:?}");
        std::thread::sleep(POLL);
    }
}

pub struct Node {
    child: Child,
    pub http: SocketAddr,
    log: PathBuf,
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

impl Node {
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// 为 `user` 签发 JWT 并发起请求（`user == "-"` 时不带 Authorization 头），返回状态码与响应体。
    pub fn request(
        &self,
        method: &str,
        path: &str,
        user: &str,
        body: &str,
    ) -> std::io::Result<(u16, String)> {
        let mut stream = TcpStream::connect_timeout(&self.http, WAIT)?;
        stream.set_read_timeout(Some(WAIT))?;
        let address = self.http;
        let length = body.len();
        let auth = if user == "-" {
            String::new()
        } else {
            format!("authorization: Bearer {}\r\n", issue_token(user))
        };
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nhost: {address}\r\n{auth}content-type: application/json\r\ncontent-length: {length}\r\nconnection: close\r\n\r\n{body}"
        )?;
        let mut response = String::new();
        stream.read_to_string(&mut response)?;
        let status = response
            .split_whitespace()
            .nth(1)
            .and_then(|code| code.parse().ok())
            .unwrap_or(0);
        let body = response.split_once("\r\n\r\n").map_or("", |(_, body)| body);
        Ok((status, body.to_string()))
    }
}

pub struct Cluster {
    pub nodes: Vec<Node>,
    pub log: PathBuf,
    pub release: PathBuf,
}

impl Cluster {
    pub fn start(directory: &Path, size: usize) -> Self {
        let storage = format!(
            "sqlite://{}?mode=rwc",
            directory.join("tasks.sqlite").display()
        );
        let cluster_id = format!("procedure-cluster-{}", std::process::id());
        let gossip: Vec<_> = (0..size).map(|_| GossipPort::reserve()).collect();
        let addresses: Vec<_> = gossip.iter().map(GossipPort::address).collect();
        let mut cluster = Self {
            nodes: Vec::new(),
            log: directory.join("jobs.log"),
            release: directory.join("release"),
        };
        for (index, reservation) in gossip.into_iter().enumerate() {
            let seeds: Vec<String> = addresses
                .iter()
                .enumerate()
                .filter(|(other, _)| *other != index)
                .map(|(_, seed)| seed.to_string())
                .collect();
            let home = directory.join(format!("node-{index}"));
            std::fs::create_dir(&home).expect("node directory");
            let shared = Shared {
                storage: &storage,
                cluster_id: &cluster_id,
                seeds: &seeds.join(","),
                log: &cluster.log,
                release: &cluster.release,
            };
            cluster.nodes.push(spawn(&home, reservation, &shared));
        }
        cluster
    }

    /// 日志里的 `(动作, 作业名, pid)` 三元组。
    pub fn lines(&self) -> Vec<(String, String, u32)> {
        let text = std::fs::read_to_string(&self.log).unwrap_or_default();
        text.lines()
            .filter_map(|line| {
                let mut parts = line.split(' ');
                let (action, name, pid) = (parts.next()?, parts.next()?, parts.next()?);
                Some((action.to_owned(), name.to_owned(), pid.parse().ok()?))
            })
            .collect()
    }
}

struct Shared<'a> {
    storage: &'a str,
    cluster_id: &'a str,
    seeds: &'a str,
    log: &'a Path,
    release: &'a Path,
}

static ISSUED_GOSSIP: Mutex<BTreeSet<u16>> = Mutex::new(BTreeSet::new());

pub struct GossipPort(UdpSocket);

impl GossipPort {
    pub fn reserve() -> Self {
        // 避开系统临时端口，防止释放到子进程绑定之间被自动分配。
        const START: u16 = 20_000;
        const SPAN: u16 = 12_768;
        let offset = (RandomState::new().hash_one(std::process::id()) % u64::from(SPAN)) as u16;
        let mut issued = ISSUED_GOSSIP.lock().expect("gossip reservations");
        for step in 0..SPAN {
            let port = START + (offset + step) % SPAN;
            if issued.contains(&port) {
                continue;
            }
            if let Ok(socket) = UdpSocket::bind(("127.0.0.1", port)) {
                issued.insert(port);
                return Self(socket);
            }
        }
        panic!("no free gossip port outside the ephemeral range");
    }

    pub fn address(&self) -> SocketAddr {
        self.0.local_addr().expect("gossip address")
    }
}

fn spawn(home: &Path, reservation: GossipPort, shared: &Shared<'_>) -> Node {
    let gossip = reservation.address();
    let addresses = home.join("addr.json");
    let log = home.join("node.log");
    let output = std::fs::File::create(&log).expect("log file");
    drop(reservation);
    let key =
        "ASdJc5G/2QMhR3mTse8JI0FnidPxHzlDYYfZ8xEvSWOB58kzEX9Zg+HHORNxr4njwScJU7Gf+cMhB1mzke/JIw=="
            .to_owned();
    let child = Command::new(env!("CARGO_BIN_EXE_kxed-example-procedure-cluster"))
        .current_dir(home)
        .env_clear()
        .env("KXED__APP__KEY", key)
        .env("KXED__AUTH__JWT__SECRET", JWT_SECRET)
        .env("KXED__TASKS__STORAGE__URL", shared.storage)
        .env("KXED__SERVER__HTTP__BIND", "127.0.0.1:0")
        .env("KXED__SERVER__ADDR_FILE", &addresses)
        .env("KXED__FABRIC__CLUSTER__ID", shared.cluster_id)
        .env("KXED__FABRIC__CLUSTER__BIND", "127.0.0.1:0")
        .env("KXED__FABRIC__GOSSIP__BIND", gossip.to_string())
        .env("KXED__FABRIC__SEEDS", shared.seeds)
        .env("JOBS_LOG", shared.log)
        .env("JOBS_RELEASE", shared.release)
        .envs(ENV.iter().copied())
        .stdin(Stdio::null())
        .stdout(output.try_clone().expect("log file"))
        .stderr(output)
        .spawn()
        .expect("spawn the example binary");
    let mut node = Node {
        child,
        http: gossip,
        log,
    };
    node.http = until("the node writes its address file", || {
        if let Some(status) = node.child.try_wait().expect("child status") {
            panic!("{} exited with {status}", node.log.display());
        }
        AddrFile::read(&addresses).ok().map(|file| file.http)
    });
    until("the node answers /healthz", || {
        let (status, _) = node.request("GET", "/healthz", "-", "").ok()?;
        (status == 200).then_some(())
    });
    node
}

fn issue_token(subject: &str) -> String {
    install_crypto_provider();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("unix epoch")
        .as_secs();
    let claims = json!({
        "iss": "procedure-cluster",
        "aud": "procedure-cluster",
        "sub": subject,
        "exp": now + 600,
    });
    let key = EncodingKey::from_base64_secret(JWT_SECRET).expect("jwt key");
    encode(&Header::new(Algorithm::HS256), &claims, &key).expect("sign jwt")
}
