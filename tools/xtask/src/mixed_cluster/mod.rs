//! C6 全能力混合负载：真实 full-backend 进程上持续提交持久 Task、发射 Event、跨进程 push 与广播、
//! 房间计分和每秒 Cron，同时逐个进程 SIGSTOP 与 SIGKILL。每次恢复后检查 WebSocket push、TCP、UDP、
//! Cron 单点触发、已接纳 Task 全部成功、504 按原键重提只落一个 Task、房间不重复入账。

mod load;
pub(crate) mod probes;
mod reconcile;

use crate::rooms_cluster::client::Client;
use crate::rooms_cluster::spawn::Cluster;
use crate::rooms_cluster::window::{rooms, score_all, settle, wait_converged, wait_stable, Books};
use crate::rooms_cluster::{session_key, shutdown, signal};
use crate::support::{self, jwt::Signer};
use anyhow::{bail, ensure, Result};
use load::{Load, Serving};
use std::process::Command;
use std::time::{Duration, Instant};

struct Run<'a> {
    client: Client,
    signer: &'a Signer,
    cluster: Cluster,
    serving: Serving,
    rooms: Vec<String>,
    books: Books,
    round: usize,
}

pub fn run() -> Result<()> {
    if !cfg!(unix) {
        bail!("mixed-cluster requires POSIX signals");
    }
    let root = support::workspace_root();
    support::run(Command::new("cargo").current_dir(&root).args([
        "build",
        "--locked",
        "-p",
        "kxed-example-full-backend",
    ]))?;
    let binary = support::target_directory(&root)?
        .join("debug")
        .join("kxed-full-backend");
    for count in [1, 3] {
        let temporary = tempfile::Builder::new()
            .prefix("kxed-mixed-cluster-")
            .tempdir()?;
        let (signer, key) = Signer::random()?;
        let env = vec![
            ("KXED__ACCESS__JWT_KEY_BASE64".to_owned(), key),
            (
                "KXED__SESSION__COOKIE__PROTECTION__KEY_BASE64".to_owned(),
                session_key()?,
            ),
            // 全部负载来自 127.0.0.1 一个限流键；本场景验证故障恢复，不验证按 IP 限流。
            (
                "KXED__SECURITY__RATE_LIMIT__REQUESTS_PER_SECOND".to_owned(),
                "20000".to_owned(),
            ),
            (
                "KXED__SECURITY__RATE_LIMIT__BURST".to_owned(),
                "40000".to_owned(),
            ),
        ];
        let cluster = Cluster::start(&binary, temporary.path(), count, env)?;
        let mut run = Run {
            client: Client::new(&signer.operator()?),
            signer: &signer,
            cluster,
            serving: Serving::default(),
            rooms: rooms(&format!("mixed{count}"), 3 * count),
            books: Books::default(),
            round: 0,
        };
        let result = run.scenario(count);
        if let Err(error) = result {
            run.cluster.cleanup();
            for log in run.cluster.logs() {
                eprintln!(
                    "=== {} ===\n{}",
                    log.display(),
                    support::failure_log_tail(&log)
                );
            }
            return Err(error);
        }
    }
    println!("PASS: mixed-cluster");
    Ok(())
}

impl Run<'_> {
    fn scenario(&mut self, count: usize) -> Result<()> {
        wait_converged(&self.client, &self.cluster, count)?;
        probes::schedule_cron(&self.client, &self.cluster)?;
        self.publish();
        let uids = (0..count).map(probes::push_uid).collect();
        let load = Load::start(&self.signer.operator()?, &self.serving, uids)?;
        let result = self.faults(count, &load);
        load.stop();
        result?;
        probes::no_panics(&self.cluster)?;
        shutdown(&mut self.cluster)
    }

    fn faults(&mut self, count: usize, load: &Load) -> Result<()> {
        score_all(&self.client, &self.cluster, &self.rooms, 7)?;
        settle(
            &self.client,
            &self.cluster,
            &mut self.books,
            &self.rooms,
            0,
            7,
        )?;
        self.check(count, load, "baseline")?;
        for index in 0..count {
            self.freeze(index, count)?;
            self.check(count, load, &format!("sigstop node={index}"))?;
            self.crash(index, count)?;
            self.check(count, load, &format!("sigkill node={index}"))?;
        }
        Ok(())
    }

    /// 冻结期间只要存活进程还够 quorum，房间就要被接管并继续落账；N=1 时冻结只持续 2s。
    fn freeze(&mut self, index: usize, count: usize) -> Result<()> {
        score_all(&self.client, &self.cluster, &self.rooms, 4)?;
        let pid = self.cluster.nodes[index].pid().expect("node runs");
        self.cluster.nodes[index].frozen = true;
        self.publish();
        signal(pid, "-STOP")?;
        let stopped = Instant::now();
        if count == 1 {
            std::thread::sleep(Duration::from_secs(2));
        } else {
            score_all(&self.client, &self.cluster, &self.rooms, 5)?;
            settle(
                &self.client,
                &self.cluster,
                &mut self.books,
                &self.rooms,
                4,
                5,
            )?;
        }
        std::thread::sleep(Duration::from_secs(3).saturating_sub(stopped.elapsed()));
        signal(pid, "-CONT")?;
        self.cluster.nodes[index].frozen = false;
        self.rejoin(count)?;
        if count == 1 {
            score_all(&self.client, &self.cluster, &self.rooms, 5)?;
            settle(
                &self.client,
                &self.cluster,
                &mut self.books,
                &self.rooms,
                4,
                5,
            )?;
        }
        self.steady()
    }

    fn crash(&mut self, index: usize, count: usize) -> Result<()> {
        score_all(&self.client, &self.cluster, &self.rooms, 3)?;
        let pid = self.cluster.nodes[index].pid().expect("node runs");
        self.cluster.nodes[index].frozen = true;
        self.publish();
        signal(pid, "-KILL")?;
        self.cluster.nodes[index].forget();
        self.cluster.nodes[index].frozen = false;
        if count > 1 {
            score_all(&self.client, &self.cluster, &self.rooms, 6)?;
            settle(
                &self.client,
                &self.cluster,
                &mut self.books,
                &self.rooms,
                3,
                6,
            )?;
        }
        self.cluster.relaunch(index)?;
        self.rejoin(count)?;
        if count == 1 {
            score_all(&self.client, &self.cluster, &self.rooms, 6)?;
            let moved = settle(
                &self.client,
                &self.cluster,
                &mut self.books,
                &self.rooms,
                3,
                6,
            )?;
            ensure!(
                moved.len() == self.rooms.len(),
                "N=1 restart kept {} activations alive",
                self.rooms.len() - moved.len()
            );
        }
        self.steady()
    }

    fn rejoin(&mut self, count: usize) -> Result<()> {
        wait_converged(&self.client, &self.cluster, count)?;
        self.publish();
        Ok(())
    }

    /// 接管与归还结束后再开一个不换激活的窗口，窗口内的计分必须原样落账。
    fn steady(&mut self) -> Result<()> {
        wait_stable(&self.client, &self.cluster, &mut self.books, &self.rooms)?;
        score_all(&self.client, &self.cluster, &self.rooms, 2)?;
        settle(
            &self.client,
            &self.cluster,
            &mut self.books,
            &self.rooms,
            0,
            2,
        )?;
        Ok(())
    }

    fn check(&mut self, count: usize, load: &Load, phase: &str) -> Result<()> {
        self.round += 1;
        let round = self.round.to_string();
        probes::websocket_push(&self.client, self.signer, &self.cluster, &round)?;
        probes::tcp_and_udp_echo(&self.cluster)?;
        let ticks = probes::cron_ticks(&self.client, &self.cluster)?;
        let mut accepted = load.accepted.drain();
        let unconfirmed = load.accepted.drain_unconfirmed();
        let resubmitted = reconcile::resubmit(&self.client, &self.cluster, &unconfirmed)?;
        accepted.extend(resubmitted.iter().cloned());
        probes::tasks_succeeded(&self.client, &self.cluster, &accepted)?;
        let tally = reconcile::resolve(&self.client, &self.cluster, &unconfirmed, &resubmitted)?;
        let unexpected = load.unexpected();
        ensure!(
            unexpected.is_empty(),
            "unexpected responses under load:\n{}",
            unexpected.join("\n")
        );
        let (tasks, audit, push) = (load.tasks.counts(), load.audit.counts(), load.push.counts());
        println!(
            "C6 N={count} {phase}: tasks ok={} unavailable={} slowest={}ms succeeded={} {tally}; audit ok={} unavailable={} slowest={}ms; push ok={} unavailable={} offline={} slowest={}ms; cron 6s={ticks}; rooms settled",
            tasks.ok, tasks.unavailable, tasks.slowest_ms, accepted.len(), audit.ok, audit.unavailable, audit.slowest_ms, push.ok, push.unavailable, push.offline, push.slowest_ms,
        );
        Ok(())
    }

    fn publish(&self) {
        self.serving.set(
            self.cluster
                .nodes
                .iter()
                .filter(|node| node.serving())
                .map(|node| node.http)
                .collect(),
        );
    }
}
