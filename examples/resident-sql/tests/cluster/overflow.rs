use super::node::{GossipPort, WAIT, until};
use kxed::app::AddrFile;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// 离开环有 64 格，第 65 次窗口内的离开才挤掉记录；机器慢时早批的记录会先出窗口，所以按批进出直到每个稳定成员都报告挤出。
const DEPARTURES: usize = 65;
const MAX_DEPARTURES: usize = 8 * BATCH;
const STABLE: usize = 13;
const BATCH: usize = 12;
const POLL: Duration = Duration::from_millis(50);
const LEASE: Duration = Duration::from_secs(10);
const RENEW: Duration = Duration::from_millis(100);
const PROBE_TTL: Duration = Duration::from_secs(3);
const FENCE_SECOND: Duration = Duration::from_secs(1);
const CLAIM_SPAN: Duration = LEASE
    .saturating_add(PROBE_TTL)
    .saturating_add(RENEW)
    .saturating_add(FENCE_SECOND);
const COUNTER: &str = "/counters/overflow";
const EVICT: &str = "kxed_placement_left_at_evict_total";

struct Process {
    child: Child,
    http: SocketAddr,
    log: PathBuf,
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if std::thread::panicking() {
            eprintln!(
                "{}: {}",
                self.log.display(),
                std::fs::read_to_string(&self.log).unwrap_or_default()
            );
        }
    }
}

impl Process {
    fn start(directory: &Path, identity: usize, reservation: GossipPort, seeds: &str) -> Self {
        let gossip = reservation.address();
        let home = directory.join(identity.to_string());
        std::fs::create_dir(&home).expect("node directory");
        let addresses = home.join("addr.json");
        let log = home.join("node.log");
        let output = std::fs::File::create(&log).expect("node log");
        let database = format!(
            "sqlite://{}?mode=rwc",
            directory.join("counters.sqlite").display()
        );
        drop(reservation);
        let child = Command::new(env!("CARGO_BIN_EXE_kxed-example-resident-sql"))
            .current_dir(&home)
            .env_clear()
            .env("TOKIO_WORKER_THREADS", "2")
            .env("KXED__DATABASE__URL", database)
            .env("KXED__SERVER__HTTP__BIND", "127.0.0.1:0")
            .env("KXED__SERVER__ADDR_FILE", &addresses)
            .env(
                "KXED__FABRIC__CLUSTER__ID",
                format!("resident-overflow-{}", std::process::id()),
            )
            .env("KXED__FABRIC__CLUSTER__BIND", "127.0.0.1:0")
            .env("KXED__FABRIC__GOSSIP__BIND", gossip.to_string())
            .env("KXED__FABRIC__NODE_ID", format!("{identity:032x}"))
            .env("KXED__FABRIC__GENERATION", "1")
            .env("KXED__FABRIC__SEEDS", seeds)
            .env("KXED__FABRIC__PLACEMENT__QUORUM", STABLE.to_string())
            .env("KXED__FABRIC__DETECTOR__GOSSIP_INTERVAL", "50ms")
            .env(
                "KXED__RESIDENTS__PLACEMENT__LEASE_RENEW_INTERVAL",
                format!("{}ms", RENEW.as_millis()),
            )
            .env(
                "KXED__RESIDENTS__PLACEMENT__LEASE_DURATION",
                format!("{}s", LEASE.as_secs()),
            )
            .env("KXED__RESIDENTS__PLACEMENT__CLAIM_GRACE", "200ms")
            .env("KXED__RESIDENTS__PLACEMENT__RELEASE_TIMEOUT", "300ms")
            .env("KXED__RESIDENTS__CALL_TIMEOUT", "2s")
            .env("KXED__RESIDENTS__DEACTIVATE_TIMEOUT", "1s")
            .stdin(Stdio::null())
            .stdout(output.try_clone().expect("node log"))
            .stderr(output)
            .spawn()
            .expect("spawn resident example");
        let mut node = Self {
            child,
            http: gossip,
            log,
        };
        node.http = until("overflow node address", || {
            assert!(
                node.child.try_wait().expect("child status").is_none(),
                "node {} exited",
                identity
            );
            AddrFile::read(&addresses).ok().map(|file| file.http)
        });
        until("overflow node health", || {
            (node.request("GET", "/healthz").0 == 200).then_some(())
        });
        node
    }

    fn request(&self, method: &str, path: &str) -> (u16, String) {
        let mut stream = TcpStream::connect_timeout(&self.http, WAIT).expect("connect HTTP");
        stream
            .set_read_timeout(Some(WAIT))
            .expect("HTTP read timeout");
        write!(stream, "{method} {path} HTTP/1.1\r\nhost: {}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n", self.http).expect("HTTP request");
        let mut response = String::new();
        stream.read_to_string(&mut response).expect("HTTP response");
        let status = response
            .split_whitespace()
            .nth(1)
            .expect("HTTP status")
            .parse()
            .expect("numeric status");
        (
            status,
            response
                .split_once("\r\n\r\n")
                .expect("HTTP body")
                .1
                .to_string(),
        )
    }

    fn metrics(&self) -> String {
        let (status, body) = self.request("GET", "/metrics");
        assert_eq!(status, 200);
        body
    }
}

fn metric(body: &str, name: &str) -> u64 {
    body.lines()
        .find_map(|line| {
            line.strip_prefix(name)?
                .strip_prefix(' ')?
                .trim()
                .parse()
                .ok()
        })
        .unwrap_or_else(|| panic!("missing metric {name}"))
}

fn overflowed(nodes: &[Process]) -> bool {
    nodes.iter().all(|node| metric(&node.metrics(), EVICT) > 0)
}

fn observe(nodes: &[Process], candidates: usize) -> bool {
    let snapshots: Vec<_> = nodes.iter().map(Process::metrics).collect();
    let active: u64 = snapshots
        .iter()
        .map(|body| metric(body, "kxed_resident_instances"))
        .sum();
    assert!(active <= 1, "two owners: {active}");
    snapshots.iter().all(|body| {
        metric(body, "kxed_placement_candidates") == candidates as u64
            && metric(body, "kxed_placement_degraded") == 0
    })
}

/// 13 个稳定成员加每批 12 个临时进程，离开环按墙钟记录；与全量测试并发争抢 CPU 时早期批次会先滑出窗口，因此在 `resident-sql` 轮次独占串行执行。
#[ignore = "multi-process placement overflow: run with the resident-sql round"]
#[test]
fn overflow_waits_a_full_takeover_span_after_sixty_five_real_departures() {
    let directory = tempfile::tempdir().expect("tempdir");
    let mut reservations: Vec<_> = (0..MAX_DEPARTURES + BATCH + STABLE)
        .map(|_| Some(GossipPort::reserve()))
        .collect();
    let seeds = format!(
        "{},{}",
        reservations[0]
            .as_ref()
            .expect("seed reservation")
            .address(),
        reservations[1]
            .as_ref()
            .expect("seed reservation")
            .address()
    );
    let mut start = |members: std::ops::Range<usize>| -> Vec<Process> {
        std::thread::scope(|scope| {
            let starting: Vec<_> = members
                .map(|index| {
                    let (directory, seeds, reservation) = (
                        directory.path(),
                        seeds.as_str(),
                        reservations[index].take().expect("gossip reservation"),
                    );
                    scope.spawn(move || Process::start(directory, index + 1, reservation, seeds))
                })
                .collect();
            starting
                .into_iter()
                .map(|node| node.join().expect("node start"))
                .collect()
        })
    };
    let stable = start(0..STABLE);
    until("two stable healthy members", || {
        observe(&stable, STABLE).then_some(())
    });
    let mut last_departure = Instant::now();
    let churn_started = Instant::now();
    let mut departed = 0;
    while departed < DEPARTURES || !overflowed(&stable) {
        assert!(
            departed < MAX_DEPARTURES,
            "{departed} real departures never overflowed one holding window"
        );
        let first = departed + STABLE;
        let transient = start(first..first + BATCH);
        let joined = churn_started.elapsed();
        until(
            "all temporary identities entered both placement views",
            || {
                (observe(&stable, transient.len() + STABLE)
                    && observe(&transient, transient.len() + STABLE))
                .then_some(())
            },
        );
        for node in &transient {
            assert_eq!(metric(&node.metrics(), "kxed_resident_instances"), 0);
        }
        last_departure = Instant::now();
        let seen = churn_started.elapsed();
        drop(transient);
        until("temporary identities left both healthy views", || {
            observe(&stable, STABLE).then_some(())
        });
        departed += BATCH;
        eprintln!(
            "overflow departures={departed} started={joined:?} joined={seen:?} left={:?}",
            churn_started.elapsed()
        );
    }
    for node in &stable {
        assert_eq!(metric(&node.metrics(), "kxed_resident_instances"), 0);
    }
    let earliest = last_departure + CLAIM_SPAN;
    let (send, receive) = mpsc::channel();
    std::thread::scope(|scope| {
        for node in &stable {
            let send = send.clone();
            scope.spawn(move || {
                let started = Instant::now();
                loop {
                    let (status, body) = node.request("GET", COUNTER);
                    if status == 200 {
                        assert_eq!(body.trim(), "0");
                        assert!(
                            Instant::now() >= earliest,
                            "cold activation preceded the full {CLAIM_SPAN:?} overflow span"
                        );
                        send.send(()).expect("reader result");
                        break;
                    }
                    assert!(
                        matches!(status, 409 | 502 | 503 | 504),
                        "GET returned {status}: {body}"
                    );
                    assert!(started.elapsed() < WAIT, "cold activation did not recover");
                    std::thread::sleep(POLL);
                }
            });
        }
        drop(send);
        let deadline = Instant::now() + WAIT;
        let mut completed = 0;
        while completed < stable.len() {
            assert!(
                observe(&stable, STABLE),
                "stable membership changed during cold activation"
            );
            for node in &stable {
                let active = metric(&node.metrics(), "kxed_resident_instances");
                if Instant::now() < earliest {
                    assert_eq!(
                        active, 0,
                        "owner activated before the overflow holding span"
                    );
                }
            }
            completed += receive.try_iter().count();
            assert!(Instant::now() < deadline, "cold readers did not finish");
            std::thread::sleep(POLL);
        }
    });
    let owners: u64 = stable
        .iter()
        .map(|node| metric(&node.metrics(), "kxed_resident_instances"))
        .sum();
    assert_eq!(owners, 1);
    for (index, node) in stable.iter().enumerate() {
        let (status, body) = node.request("POST", COUNTER);
        assert_eq!(status, 200, "{body}");
        assert_eq!(body.trim().parse::<usize>().expect("counter"), index + 1);
        assert!(observe(&stable, STABLE));
    }
    eprintln!(
        "overflow PASS departures={DEPARTURES} claim_span={CLAIM_SPAN:?} since_final_batch_kill={:?} owners={owners}",
        last_departure.elapsed()
    );
}
