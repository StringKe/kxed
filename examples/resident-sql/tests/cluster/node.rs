//! 真实进程编排：每个节点是一次 `kxed-example-resident-sql` binary 启动，全部节点共用一个 SQLite 文件。
//! `Node` 在 Drop 里 SIGKILL 并回收子进程，用例 panic 时同样不留进程。

use kxed::app::AddrFile;
use std::collections::{hash_map::RandomState, BTreeSet};
use std::hash::BuildHasher;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const WAIT: Duration = kxed::testing::EVENT_LIMIT;
const POLL: Duration = Duration::from_millis(100);
const ACTIVE: &str = "kxed_resident_instances";

/// 接管窗口取框架下限 1s，冻结与崩溃的接管都落在单个用例的期限内；各进程取值必须相同。
const RESIDENT_ENV: &[(&str, &str)] = &[
    ("KXED__RESIDENTS__PLACEMENT__LEASE_RENEW_INTERVAL", "100ms"),
    ("KXED__RESIDENTS__PLACEMENT__LEASE_DURATION", "500ms"),
    ("KXED__RESIDENTS__PLACEMENT__CLAIM_GRACE", "200ms"),
    ("KXED__RESIDENTS__PLACEMENT__RELEASE_TIMEOUT", "300ms"),
    ("KXED__RESIDENTS__CALL_TIMEOUT", "2s"),
    ("KXED__RESIDENTS__DEACTIVATE_TIMEOUT", "1s"),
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

    fn signal(&self, signal: &str) {
        let pid = self.pid().to_string();
        let status = Command::new("kill").args([signal, &pid]).status();
        assert!(status.expect("kill").success(), "kill {signal} {pid}");
    }

    fn stopped(&self) -> bool {
        let pid = self.pid().to_string();
        let output = Command::new("ps")
            .args(["-o", "stat=", "-p", &pid])
            .output();
        output
            .expect("ps")
            .stdout
            .trim_ascii_start()
            .starts_with(b"T")
    }

    /// 返回时进程已处于停止状态，之后的调用不会再被它执行。
    pub fn freeze(&self) {
        self.signal("-STOP");
        until("the node enters the stopped state", || {
            self.stopped().then_some(())
        });
    }

    pub fn resume(&self) {
        self.signal("-CONT");
    }

    pub fn request(&self, method: &str, path: &str) -> std::io::Result<(u16, String)> {
        let mut stream = TcpStream::connect_timeout(&self.http, WAIT)?;
        stream.set_read_timeout(Some(WAIT))?;
        let address = self.http;
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nhost: {address}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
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

    /// 本进程当前激活的 Resident 实例数；用例只用一个计数器，取值 1 即本进程是它的 owner。
    pub fn instances(&self) -> Option<u64> {
        let (status, body) = self.request("GET", "/metrics").ok()?;
        (status == 200).then_some(())?;
        body.lines().find_map(|line| {
            let value = line.strip_prefix(ACTIVE)?.strip_prefix(' ')?;
            value.trim().parse::<f64>().ok().map(|value| value as u64)
        })
    }
}

pub struct Cluster {
    pub nodes: Vec<Node>,
}

impl Cluster {
    /// `directory` 下的 `counters.sqlite` 是各代集群共用的权威存储，`generation` 区分同一目录里的先后两代进程。
    pub fn start(directory: &Path, generation: &str, size: usize) -> Self {
        let database = format!(
            "sqlite://{}?mode=rwc",
            directory.join("counters.sqlite").display()
        );
        let cluster_id = format!("resident-sql-{}-{generation}", std::process::id());
        let gossip: Vec<_> = (0..size).map(|_| GossipPort::reserve()).collect();
        let addresses: Vec<_> = gossip.iter().map(GossipPort::address).collect();
        let mut gossip = gossip.into_iter();
        let mut cluster = Self { nodes: Vec::new() };
        for index in 0..size {
            let seeds: Vec<String> = addresses
                .iter()
                .enumerate()
                .filter(|(other, _)| *other != index)
                .map(|(_, seed)| seed.to_string())
                .collect();
            let home = directory.join(format!("{generation}-{index}"));
            std::fs::create_dir(&home).expect("node directory");
            let node = spawn(
                &home,
                &database,
                &cluster_id,
                gossip.next().expect("reserved gossip port"),
                &seeds.join(","),
            );
            cluster.nodes.push(node);
        }
        cluster
    }

    /// 等到 `candidates` 里恰好一个进程持有计数器实例，返回它的下标。
    pub fn owner_among(&self, candidates: &[usize]) -> usize {
        until("exactly one process owns the counter", || {
            let mut owners = Vec::new();
            for index in candidates {
                match self.nodes[*index].instances()? {
                    0 => {}
                    1 => owners.push(*index),
                    more => panic!("node {index} holds {more} instances of one counter"),
                }
            }
            (owners.len() == 1).then(|| owners[0])
        })
    }
}

static ISSUED_GOSSIP: Mutex<BTreeSet<u16>> = Mutex::new(BTreeSet::new());

pub struct GossipPort(UdpSocket);

impl GossipPort {
    pub fn reserve() -> Self {
        // 与 xtask 端口预留器相同：避开系统临时端口，防止释放到子进程绑定之间被自动分配。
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

fn spawn(
    home: &Path,
    database: &str,
    cluster_id: &str,
    reservation: GossipPort,
    seeds: &str,
) -> Node {
    let gossip = reservation.address();
    let addresses = home.join("addr.json");
    let log = home.join("node.log");
    let output = std::fs::File::create(&log).expect("log file");
    drop(reservation);
    let child = Command::new(env!("CARGO_BIN_EXE_kxed-example-resident-sql"))
        .current_dir(home)
        .env_clear()
        .env("KXED__DATABASE__URL", database)
        .env("KXED__SERVER__HTTP__BIND", "127.0.0.1:0")
        .env("KXED__SERVER__ADDR_FILE", &addresses)
        .env("KXED__FABRIC__CLUSTER__ID", cluster_id)
        .env("KXED__FABRIC__CLUSTER__BIND", "127.0.0.1:0")
        .env("KXED__FABRIC__GOSSIP__BIND", gossip.to_string())
        .env("KXED__FABRIC__SEEDS", seeds)
        .env("KXED__FABRIC__PLACEMENT__QUORUM", "2")
        .envs(RESIDENT_ENV.iter().copied())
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
        let (status, _) = node.request("GET", "/healthz").ok()?;
        (status == 200).then_some(())
    });
    node
}
