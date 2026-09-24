//! 多实例 TCP echo 对照：不经过 kxed，只测实例数增加时网络路径本身能否线性扩展，
//! 用来区分框架瓶颈与宿主网络栈瓶颈。

mod echo;

use kxed::serde::{Deserialize, Serialize};
use kxed_bench::epoch_ms;
use kxed_bench::launch::{ports, Instance, Launcher, HOST_ENV};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{ChildStdin, ChildStdout};

const WORKER_ENV: &str = "KXED_NETWORK_CONTROL_WORKER";
const PORT_ENV: &str = "KXED_NETWORK_CONTROL_PORT";
const LEVELS: [usize; 5] = [1, 2, 4, 8, 10];
const WINDOWS: [usize; 2] = [1, 32];
const VARIANTS: [&str; 2] = ["local_pair", "cross_instance"];
const PAYLOAD_BYTES: usize = 64;
const DURATION_MS: u64 = 2000;
const REPETITIONS: usize = 3;
const LEAD_MS: u64 = 500;

#[derive(Debug, Serialize, Deserialize)]
#[serde(crate = "kxed::serde")]
enum Command {
    Run {
        target: SocketAddr,
        window: usize,
        start_ms: u64,
        duration_ms: u64,
    },
    Stop,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(crate = "kxed::serde")]
enum Reply {
    Ready { pid: u32, server: SocketAddr },
    Done(Outcome),
    Stopped,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(crate = "kxed::serde")]
struct Outcome {
    pid: u32,
    target: SocketAddr,
    round_trips: u64,
    elapsed_seconds: f64,
    p50_us: u64,
    p99_us: u64,
    cpu_seconds: f64,
}

pub(super) fn requested() -> bool {
    std::env::args().any(|arg| arg == "--network-control") || std::env::var_os(WORKER_ENV).is_some()
}

pub(super) fn main() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("network control runtime");
    let result = runtime.block_on(async {
        if std::env::var_os(WORKER_ENV).is_some() {
            echo::run().await
        } else {
            sweep().await
        }
    });
    if let Err(error) = result {
        eprintln!("NETWORK_CONTROL FAIL: {error}");
        std::process::exit(1);
    }
}

async fn sweep() -> Result<(), String> {
    let launcher = Launcher::from_env()?;
    println!(
        "NETWORK_CONTROL_CONFIG {}",
        kxed::serde_json::json!({
            "levels": LEVELS, "variants": VARIANTS, "windows": WINDOWS, "payload_bytes": PAYLOAD_BYTES,
            "duration_ms": DURATION_MS, "repetitions": REPETITIONS, "tcp_nodelay": true,
            "runtime": "one current_thread runtime per instance hosting its echo server and its client",
            "cross_instance": "client of instance i talks to the echo server of instance (i+1)%N; skipped at N=1",
            "aggregate": "sum of instance round trips divided by the slowest instance elapsed time",
            "ratio": "median aggregate divided by the local_pair N=1 median at the same window",
            "launcher": launcher.kind(), "launcher_settings": launcher.settings(),
            "instances": launcher.instances(LEVELS[LEVELS.len() - 1])?,
        })
    );
    let mut baseline = HashMap::new();
    for n in LEVELS {
        let mut workers = start(&launcher, n).await?;
        let result = level(&mut workers, &mut baseline).await;
        let mut failures: Vec<_> = result.err().into_iter().collect();
        for worker in &mut workers {
            if let Err(error) = worker.stop().await {
                failures.push(error);
            }
        }
        if !failures.is_empty() {
            return Err(failures.join("; "));
        }
    }
    Ok(())
}

async fn level(workers: &mut [Worker], baseline: &mut HashMap<usize, f64>) -> Result<(), String> {
    let n = workers.len();
    let variants: Vec<&'static str> = VARIANTS
        .into_iter()
        .filter(|variant| n > 1 || *variant == "local_pair")
        .collect();
    let mut rates: HashMap<(&str, usize), Vec<f64>> = HashMap::new();
    for repetition in 1..=REPETITIONS {
        for window in WINDOWS {
            for variant in variants.iter().copied() {
                let outcomes = trial(workers, variant, window).await?;
                let round_trips: u64 = outcomes.iter().map(|row| row.round_trips).sum();
                let elapsed = outcomes
                    .iter()
                    .map(|row| row.elapsed_seconds)
                    .fold(0.0, f64::max);
                let rate = round_trips as f64 / elapsed;
                println!(
                    "NETWORK_CONTROL_SAMPLE {}",
                    kxed::serde_json::json!({
                        "n": n, "variant": variant, "window": window, "repetition": repetition,
                        "payload_bytes": PAYLOAD_BYTES, "round_trips": round_trips, "elapsed_seconds": elapsed,
                        "round_trips_per_second": rate,
                        "cpu_seconds": outcomes.iter().map(|row| row.cpu_seconds).sum::<f64>(),
                        "workers": outcomes,
                    })
                );
                rates.entry((variant, window)).or_default().push(rate);
            }
        }
    }
    for window in WINDOWS {
        for variant in variants.iter().copied() {
            let mut samples = rates.remove(&(variant, window)).unwrap_or_default();
            samples.sort_by(f64::total_cmp);
            let median = samples[samples.len() / 2];
            if n == 1 && variant == "local_pair" {
                baseline.insert(window, median);
            }
            let base = baseline
                .get(&window)
                .copied()
                .ok_or("missing local_pair N=1 baseline")?;
            println!(
                "NETWORK_CONTROL {}",
                kxed::serde_json::json!({
                    "n": n, "variant": variant, "window": window, "payload_bytes": PAYLOAD_BYTES,
                    "repetitions": samples.len(), "median_round_trips_per_second": median,
                    "per_instance_round_trips_per_second": median / n as f64,
                    "ratio_vs_n1": median / base, "baseline": format!("local_pair n=1 window={window}"),
                })
            );
        }
    }
    Ok(())
}

async fn trial(
    workers: &mut [Worker],
    variant: &str,
    window: usize,
) -> Result<Vec<Outcome>, String> {
    let n = workers.len();
    let servers = workers
        .iter()
        .map(|worker| worker.server.ok_or("worker has no echo server"))
        .collect::<Result<Vec<_>, _>>()?;
    let start_ms = epoch_ms() + LEAD_MS;
    for (index, worker) in workers.iter_mut().enumerate() {
        let target = match variant {
            "local_pair" => servers[index],
            _ => servers[(index + 1) % n],
        };
        let command = Command::Run {
            target,
            window,
            start_ms,
            duration_ms: DURATION_MS,
        };
        worker.send(&command).await?;
    }
    let limit = Duration::from_millis(LEAD_MS + DURATION_MS) + Duration::from_secs(10);
    let mut outcomes = Vec::with_capacity(n);
    for worker in workers.iter_mut() {
        let reply = tokio::time::timeout(limit, worker.receive())
            .await
            .map_err(|_| format!("network worker {} run timeout", worker.pid))??;
        match reply {
            Reply::Done(outcome)
                if outcome.pid == worker.pid
                    && outcome.round_trips > 0
                    && outcome.elapsed_seconds.is_finite()
                    && outcome.elapsed_seconds * 1000.0 >= DURATION_MS as f64 =>
            {
                outcomes.push(outcome)
            }
            reply => return Err(format!("invalid network worker result: {reply:?}")),
        }
    }
    Ok(outcomes)
}

async fn start(launcher: &Launcher, n: usize) -> Result<Vec<Worker>, String> {
    let mut workers = Vec::with_capacity(n);
    for index in 0..n {
        workers.push(Worker::spawn(launcher, index)?);
    }
    let limit = Duration::from_secs(10) + launcher.startup_allowance();
    for worker in &mut workers {
        worker.ready(limit).await?;
    }
    Ok(workers)
}

struct Worker {
    pid: u32,
    server: Option<SocketAddr>,
    child: Instance,
    input: ChildStdin,
    output: Lines<BufReader<ChildStdout>>,
}

impl Worker {
    fn spawn(launcher: &Launcher, index: usize) -> Result<Self, String> {
        let mut child = launcher
            .launch(
                index,
                std::env::current_exe().map_err(|error| error.to_string())?,
            )
            .env(WORKER_ENV, "1")
            .env(PORT_ENV, launcher.port(ports::ECHO).to_string())
            .env(HOST_ENV, launcher.host(index)?.to_string())
            .stdio(Stdio::piped(), Stdio::piped(), Stdio::inherit())
            .spawn()?;
        Ok(Self {
            pid: child.id().ok_or("missing network worker pid")?,
            server: None,
            input: child.stdin().ok_or("missing network worker stdin")?,
            output: BufReader::new(child.stdout().ok_or("missing network worker stdout")?).lines(),
            child,
        })
    }

    async fn ready(&mut self, limit: Duration) -> Result<(), String> {
        let reply = tokio::time::timeout(limit, self.receive())
            .await
            .map_err(|_| "network worker startup timeout")??;
        match reply {
            Reply::Ready { pid, server } => {
                self.pid = self
                    .child
                    .identify(pid)
                    .map_err(|error| format!("invalid network worker identity: {error}"))?;
                self.server = Some(server);
                Ok(())
            }
            reply => Err(format!("invalid network worker greeting: {reply:?}")),
        }
    }

    async fn send(&mut self, command: &Command) -> Result<(), String> {
        let mut data = kxed::serde_json::to_vec(command).map_err(|error| error.to_string())?;
        data.push(b'\n');
        self.input
            .write_all(&data)
            .await
            .map_err(|error| format!("network worker {}: {error}", self.pid))
    }

    async fn receive(&mut self) -> Result<Reply, String> {
        let line = self
            .output
            .next_line()
            .await
            .map_err(|error| error.to_string())?
            .ok_or_else(|| format!("network worker {} closed its reply pipe", self.pid))?;
        kxed::serde_json::from_str(&line)
            .map_err(|error| format!("network worker {} reply: {error}", self.pid))
    }

    async fn stop(&mut self) -> Result<(), String> {
        let result = async {
            self.send(&Command::Stop).await?;
            match tokio::time::timeout(Duration::from_secs(5), self.receive()).await {
                Ok(Ok(Reply::Stopped)) => {}
                _ => return Err(format!("network worker {} did not confirm stop", self.pid)),
            }
            let status = tokio::time::timeout(Duration::from_secs(5), self.child.wait())
                .await
                .map_err(|_| format!("network worker {} exit timeout", self.pid))?
                .map_err(|error| error.to_string())?;
            if status.success() {
                Ok(())
            } else {
                Err(format!("network worker {} exit: {status}", self.pid))
            }
        }
        .await;
        if result.is_err() {
            let _ = self.child.start_kill();
            let _ = tokio::time::timeout(Duration::from_secs(5), self.child.wait()).await;
        }
        result
    }
}
