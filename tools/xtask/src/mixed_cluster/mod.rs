//! C6 全能力混合负载：真实 full-backend 进程上持续提交持久 Task、发射 Event、跨进程 push 与广播、房间计分和每秒 Cron，基线后外部持写锁制造发射的 503 与 504，再逐个进程 SIGSTOP 与 SIGKILL。
//! 每次恢复后检查 WebSocket push、TCP、UDP、Cron 单点触发、已接纳 Task 全部成功、504 按原键重提只落一个 Task、durable 账本恰好一次、房间不重复入账。

mod audit;
mod idle;
mod load;
pub(crate) mod probes;
mod reconcile;
mod write_lock;

use crate::rooms_cluster::client::Client;
use crate::rooms_cluster::ledger::Tally;
use crate::rooms_cluster::spawn::Cluster;
use crate::rooms_cluster::window::{
    Books, Settled, rooms, score_all, settle, wait_converged, wait_stable,
};
use crate::rooms_cluster::{session_key, shutdown, signal};
use crate::support::freeze::stop_outside_write_lock;
use crate::support::{self, jwt::Signer};
use anyhow::{Result, bail, ensure};
use load::{Load, Serving};
use std::process::Command;
use std::time::Instant;

struct Run<'a> {
    client: Client,
    signer: &'a Signer,
    cluster: Cluster,
    serving: Serving,
    rooms: Vec<String>,
    books: Books,
    round: usize,
    unknown: usize,
}

pub fn run() -> Result<()> {
    if !cfg!(unix) {
        bail!("mixed-cluster requires POSIX signals");
    }
    ensure!(
        crate::doctor::probe(&[&["sqlite3", "--version"]]).is_some(),
        "mixed-cluster needs the sqlite3 command-line shell on PATH to hold the shared write lock"
    );
    let root = support::workspace_root();
    support::run(Command::new("cargo").current_dir(&root).args([
        "build",
        "--locked",
        "-p",
        "kxed-example-full-backend",
    ]))?;
    let binary = support::target_directory(&root)?
        .join("debug")
        .join("kxed-example-full-backend");
    for count in [1, 3] {
        let temporary = tempfile::Builder::new()
            .prefix("kxed-mixed-cluster-")
            .tempdir()?;
        let (signer, key) = Signer::random()?;
        // 业务库与 Task 存储同一个 SQLite 文件：durable 账本跨进程可查，冻结时避开写锁也只需看这一个文件。
        let database = format!(
            "sqlite://{}?mode=rwc",
            temporary.path().join("tasks.sqlite").display()
        );
        let env = vec![
            ("KXED__DATABASE__URL".to_owned(), database),
            (
                "KXED__SERVER__WEBSOCKET__READ_IDLE_TIMEOUT".to_owned(),
                idle::READ_IDLE_SETTING.to_owned(),
            ),
            ("KXED__AUTH__JWT__SECRET".to_owned(), key),
            (
                "KXED__SESSION__COOKIE__PROTECTION__KEY".to_owned(),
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
            unknown: 0,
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
        let window = self.score(7)?;
        self.settle(Tally::default(), window)?;
        self.check(count, load, "baseline")?;
        let (rejected, unconfirmed) =
            write_lock::provoke(&self.cluster.database(), &load.emissions, &load.burst)?;
        println!(
            "C6 N={count} sqlite write lock: audit rejected={rejected} unconfirmed={unconfirmed}"
        );
        let ledger = self.check(count, load, "after sqlite write lock")?;
        ensure!(
            ledger.rejected > 0 && ledger.resent > 0,
            "the write lock window reconciled {ledger:?}; both rejected and resent emits are needed"
        );
        for index in 0..count {
            self.freeze(index, count)?;
            self.check(count, load, &format!("sigstop node={index}"))?;
            self.crash(index, count)?;
            self.check(count, load, &format!("sigkill node={index}"))?;
        }
        Ok(())
    }

    /// 冻结期间只要存活进程还够 quorum，房间就要被接管并继续落账；冻结至少跨过一个 WebSocket 读空闲期限。
    fn freeze(&mut self, index: usize, count: usize) -> Result<()> {
        let mut carried = self.score(4)?;
        let pid = self.cluster.nodes[index].pid().expect("node runs");
        self.cluster.nodes[index].frozen = true;
        self.publish();
        let node = &self.cluster.nodes[index];
        let mut sockets = idle::Sockets::open(&self.client, self.signer, node, self.round)?;
        stop_outside_write_lock(pid, &self.cluster.database())?;
        let stopped = Instant::now();
        sockets.talk_while_frozen()?;
        if count > 1 {
            let window = self.score(5)?;
            self.settle(std::mem::take(&mut carried), window)?;
        }
        std::thread::sleep(idle::FREEZE_AT_LEAST.saturating_sub(stopped.elapsed()));
        signal(pid, "-CONT")?;
        sockets.after_resume(&self.client, Instant::now())?;
        self.cluster.nodes[index].frozen = false;
        self.rejoin(count)?;
        if count == 1 {
            let window = self.score(5)?;
            self.settle(carried, window)?;
        }
        self.steady()
    }

    fn crash(&mut self, index: usize, count: usize) -> Result<()> {
        let mut carried = self.score(3)?;
        let pid = self.cluster.nodes[index].pid().expect("node runs");
        self.cluster.nodes[index].frozen = true;
        self.publish();
        signal(pid, "-KILL")?;
        self.cluster.nodes[index].forget();
        self.cluster.nodes[index].frozen = false;
        if count > 1 {
            let window = self.score(6)?;
            self.settle(std::mem::take(&mut carried), window)?;
        }
        self.cluster.relaunch(index)?;
        self.rejoin(count)?;
        if count == 1 {
            let window = self.score(6)?;
            let moved = self.settle(carried, window)?.moved;
            ensure!(
                moved.len() == self.rooms.len(),
                "N=1 restart kept {} activations alive",
                self.rooms.len() - moved.len()
            );
        }
        self.steady()
    }

    fn score(&self, points: u64) -> Result<Tally> {
        score_all(&self.client, &self.cluster, &self.rooms, points)
    }

    fn settle(&mut self, carried: Tally, window: Tally) -> Result<Settled> {
        let settled = settle(
            &self.client,
            &self.cluster,
            &mut self.books,
            &self.rooms,
            carried,
            window,
        )?;
        self.unknown += settled.unknown;
        Ok(settled)
    }

    fn rejoin(&mut self, count: usize) -> Result<()> {
        wait_converged(&self.client, &self.cluster, count)?;
        self.publish();
        Ok(())
    }

    /// 接管与归还结束后再开一个不换激活的窗口，窗口内的计分必须原样落账。
    fn steady(&mut self) -> Result<()> {
        wait_stable(&self.client, &self.cluster, &mut self.books, &self.rooms)?;
        let window = self.score(2)?;
        self.settle(Tally::default(), window)?;
        Ok(())
    }

    fn check(&mut self, count: usize, load: &Load, phase: &str) -> Result<audit::Ledger> {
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
        let ledger = audit::reconcile(&self.client, &self.cluster, load.emissions.drain())?;
        let every = audit::every_process(&self.client, &self.cluster, &load.emissions, &round)?;
        let unexpected = load.unexpected();
        ensure!(
            unexpected.is_empty(),
            "unexpected responses under load:\n{}",
            unexpected.join("\n")
        );
        let (tasks, audit, push) = (load.tasks.counts(), load.audit.counts(), load.push.counts());
        println!(
            "C6 N={count} {phase}: tasks ok={} unavailable={} slowest={}ms succeeded={} {tally}; audit ok={} unavailable={} unconfirmed={} slowest={}ms ledger once={} resent={} rejected_empty={} every_process={every}/process; push ok={} unavailable={} offline={} unconfirmed={} slowest={}ms; cron 6s={ticks}; rooms settled unknown={}",
            tasks.ok,
            tasks.unavailable,
            tasks.slowest_ms,
            accepted.len(),
            audit.ok,
            audit.unavailable,
            audit.unconfirmed,
            audit.slowest_ms,
            ledger.delivered,
            ledger.resent,
            ledger.rejected,
            push.ok,
            push.unavailable,
            push.offline,
            push.unconfirmed,
            push.slowest_ms,
            std::mem::take(&mut self.unknown),
        );
        Ok(ledger)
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
