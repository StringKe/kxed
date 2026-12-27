//! 跨 revision 混跑：基线 revision 与 HEAD 各一个 full-backend image，三个容器共用一份 SQLite Task 库、业务库与一个 Fabric 集群。
//! `HELLO_VERSION` 与 Task `ENVELOPE_FORMAT` 都相同时逐台替换；Hello 不同时新进程必须被拒绝、`/readyz` 503，再整批替换；信封格式不同时先让在途 Task 跑完再整批替换。
//! 每个稳定状态都核对 Task 全部成功、504 按原键重提只落一个、Cron 每个 occurrence 一个 Task、durable 投递每个订阅者一行、房间可达，停机的容器以 0 退出。

mod cluster;
mod fly;
mod image;
pub(crate) mod ledger;
mod notify;
pub(crate) mod probes;
mod verdict;

use crate::doctor;
use crate::rooms_cluster::client::Client;
use crate::rooms_cluster::session_key;
use crate::support::evidence::Evidence;
use crate::support::{self, idempotent::Keys, jwt::Signer};
use anyhow::{Result, bail, ensure};
use cluster::{Cluster, NODES};
use ledger::Ledger;
use probes::Batch;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};
use verdict::{Plan, Versions};

pub const USAGE: &str = "upgrade-mix build <rev> | upgrade-mix run --base <rev> [--backend sqlite] | upgrade-mix build-notify | upgrade-mix notify-history [batch|rolling]";
/// reliability 步骤读这个变量取基线 revision；没有设置时记 UNKNOWN。
pub const BASE_VARIABLE: &str = "KXED_UPGRADE_MIX_BASE";
const OBSERVE_WITHIN: Duration = Duration::from_secs(60);
/// Hello 被拒之后新进程要一直不就绪，不是启动中的短暂 503。
const REJECTED_HOLD: Duration = Duration::from_secs(5);
const IN_FLIGHT_MILLIS: u64 = 2_000;

#[derive(Debug, PartialEq, Eq)]
enum Action {
    Build(String),
    Run(String),
}

fn parse(args: &[String]) -> Result<Action> {
    match args {
        [build, revision] if build == "build" => Ok(Action::Build(revision.clone())),
        [run, rest @ ..] if run == "run" => {
            let mut base = None;
            let mut rest = rest.iter();
            while let Some(flag) = rest.next() {
                let Some(value) = rest.next() else {
                    bail!("{flag} needs a value; usage: {USAGE}");
                };
                match flag.as_str() {
                    "--base" => base = Some(value.clone()),
                    // 共享 Task 库是 named volume 里的 SQLite 文件；其他后端要容器可达的测试服务，拒绝而不是静默换成 SQLite。
                    "--backend" if value == "sqlite" => {}
                    "--backend" => {
                        bail!("upgrade-mix runs on the sqlite backend only, got {value}")
                    }
                    _ => bail!("unknown option {flag}; usage: {USAGE}"),
                }
            }
            match base {
                Some(base) => Ok(Action::Run(base)),
                None => bail!("--base <rev> is required; usage: {USAGE}"),
            }
        }
        _ => bail!("usage: {USAGE}"),
    }
}

pub fn run(args: Vec<String>) -> Result<()> {
    match args.as_slice() {
        [only] if only == "build-notify" => return notify::history::build(),
        [command] if command == "notify-history" => return notify::history::run(None),
        [command, only] if command == "notify-history" => return notify::history::run(Some(only)),
        _ => {}
    }
    match parse(&args)? {
        Action::Build(revision) => {
            let revision = image::resolve(&revision)?;
            image::build(&revision)?;
            fly::build(&revision)
        }
        Action::Run(base) => {
            evidence(&base)?.print("upgrade-mix");
            Ok(())
        }
    }
}

pub fn evidence_from_env() -> Result<Evidence> {
    match std::env::var(BASE_VARIABLE) {
        Ok(base) if !base.is_empty() => evidence(&base),
        _ => Ok(Evidence::Unknown(format!(
            "{BASE_VARIABLE} is not set to the previous closeout revision"
        ))),
    }
}

/// Docker 不可达或两个 image 没有按各自 revision 构建时记 UNKNOWN，并写出补齐的命令。
pub fn evidence(base: &str) -> Result<Evidence> {
    let docker: &[&str] = &["docker", "version", "--format", "{{.Server.Version}}"];
    if doctor::probe(&[docker]).is_none() {
        return Ok(Evidence::Unknown(
            "Docker daemon is not reachable; start Docker Desktop or OrbStack".to_owned(),
        ));
    }
    let (base, head) = (image::resolve(base)?, image::resolve("HEAD")?);
    ensure!(
        base != head,
        "--base resolves to HEAD {head}; give the previous closeout revision"
    );
    let versions = (image::versions(&base)?, image::versions(&head)?);
    let plan = verdict::expect(versions.0, versions.1);
    // fly-tenant 的 image 只在逐台替换时用到。
    let missing: Vec<String> = [&base, &head]
        .into_iter()
        .filter(|revision| {
            !image::labelled(revision) || (plan == Plan::Rolling && !fly::built(revision))
        })
        .map(|revision| format!("cargo xtask upgrade-mix build {}", image::short(revision)))
        .collect();
    if !missing.is_empty() {
        return Ok(Evidence::Unknown(format!(
            "images are missing; run {}",
            missing.join(" and ")
        )));
    }
    let base_has_ledger = image::has_path(&base, ledger::SOURCE);
    println!(
        "upgrade-mix base {} {:?} -> HEAD {} {:?}: {plan:?}, base ledger routes: {base_has_ledger}",
        image::short(&base),
        versions.0,
        image::short(&head),
        versions.1
    );
    let notifications = scenario(
        &image::tag(&base),
        &image::tag(&head),
        versions,
        base_has_ledger,
    )?;
    // Livecell 的混跑要基线与 HEAD 进程在同一个 Fabric 集群里同时服务；整批替换没有可混跑的窗口。
    match plan {
        Plan::Rolling => {
            fly::scenario(&base, &head)?;
            println!("PASS: upgrade-mix fly historical revisions");
        }
        Plan::Batch => println!(
            "upgrade-mix fly: skipped, HELLO_VERSION or ENVELOPE_FORMAT differs so the revisions are replaced in one batch"
        ),
    }
    historical(notifications)
}

/// 基线上的通知混跑通过之后，再核对裸 subject 存量行的迁移；那组基线 image 缺失时整体记 UNKNOWN 并给出补齐命令。
fn historical(guarded: Evidence) -> Result<Evidence> {
    combined(guarded, notify::history::evidence)
}

fn combined(guarded: Evidence, history: impl FnOnce() -> Result<Evidence>) -> Result<Evidence> {
    if guarded != Evidence::Pass {
        return Ok(guarded);
    }
    let history = history()?;
    history.print("upgrade-mix notify bare-subject migration");
    Ok(history)
}

struct Run {
    client: Client,
    keys: Keys,
    plan: Plan,
    /// 只按 Hello 判断的握手结论：先换上的 HEAD 进程应当加入集群还是被拒绝。
    handshake: Plan,
    /// 信封格式不同：HEAD 读不懂基线写下的 Task 记录，停机前要先让在途 Task 跑完。
    drain: bool,
    /// 替换前提交、可能正在被停机进程执行的 Task，在下一个稳定状态里核对。
    pending: Batch,
    fences: BTreeMap<String, u64>,
    ledger: Ledger,
    notices: notify::Notices,
}

fn scenario(
    base: &str,
    head: &str,
    versions: (Versions, Versions),
    base_has_ledger: bool,
) -> Result<Evidence> {
    let (signer, jwt) = Signer::random()?;
    let secrets = [jwt, session_key()?, support::random_hex(32)?];
    let secrets = cluster::SECRETS.into_iter().zip(secrets).collect();
    let mut cluster = Cluster::create(secrets, cluster::full_backend_env())?;
    let mut run = Run {
        client: Client::new(&signer.operator()?),
        keys: Keys::new("upgrade-mix")?,
        plan: verdict::expect(versions.0, versions.1),
        handshake: verdict::handshake(versions.0, versions.1),
        drain: versions.0.envelope != versions.1.envelope,
        pending: Batch::default(),
        fences: BTreeMap::new(),
        ledger: Ledger::new(head, base_has_ledger),
        notices: notify::Notices::new(&signer, head)?,
    };
    let result = run.drive(&mut cluster, base, head);
    if result.is_err() {
        cluster.print_logs();
    }
    cluster.remove();
    result.map(|()| run.notices.evidence())
}

impl Run {
    fn drive(&mut self, cluster: &mut Cluster, base: &str, head: &str) -> Result<()> {
        for index in 0..NODES {
            cluster.launch(index, base)?;
        }
        probes::converged(&self.client, cluster)?;
        self.notices.prepare(&self.client, cluster)?;
        self.ledger
            .track(probes::schedule_cron(&self.client, cluster)?);
        self.check(cluster, "base")?;
        // Hello 相同而信封格式不同时没有安全的混跑窗口，不先换一台观察。
        let first = if self.plan == Plan::Rolling || self.handshake == Plan::Batch {
            self.replace(cluster, 0, head)?;
            let observed = self.observe(cluster)?;
            verdict::confirm(self.handshake, observed)?;
            1
        } else {
            0
        };
        match self.plan {
            Plan::Rolling => {
                self.check(cluster, "rolling node=0")?;
                for index in 1..NODES {
                    self.replace(cluster, index, head)?;
                    self.check(cluster, &format!("rolling node={index}"))?;
                }
            }
            Plan::Batch => self.batch(cluster, first, head)?,
        }
        probes::no_faults(&cluster.logs()?, !self.drain)?;
        println!(
            "PASS: upgrade-mix Task/Cron/durable/rooms {:?} (notification evidence reported separately)",
            self.plan
        );
        Ok(())
    }

    /// 停下 `first..NODES` 的基线进程再全部换成 HEAD。信封格式相同时带着一批在途 Task 停机，由 HEAD 接手；不同时 HEAD 读不懂基线写下的记录，先核对一轮让在途 Task 全部跑完。
    fn batch(&mut self, cluster: &mut Cluster, first: usize, head: &str) -> Result<()> {
        if self.drain {
            self.check(cluster, "drained")?;
        } else {
            let batch = probes::submit(&self.client, cluster, &self.keys, NODES, IN_FLIGHT_MILLIS)?;
            self.pending.extend(batch);
            self.ledger.emit(&self.client, cluster, &self.keys)?;
        }
        for index in first..NODES {
            cluster.stop(index)?;
        }
        for index in first..NODES {
            cluster.launch(index, head)?;
        }
        cluster.include(0);
        self.check(cluster, "batch")
    }

    /// 停机前先提交一批 2s 的 Task，停机的进程要么排空它们，要么由其余进程接手。
    fn replace(&mut self, cluster: &mut Cluster, index: usize, image: &str) -> Result<()> {
        let batch = probes::submit(
            &self.client,
            cluster,
            &self.keys,
            2 * NODES,
            IN_FLIGHT_MILLIS,
        )?;
        self.pending.extend(batch);
        self.ledger.emit(&self.client, cluster, &self.keys)?;
        cluster.stop(index)?;
        cluster.launch(index, image)
    }

    fn observe(&self, cluster: &mut Cluster) -> Result<Option<Plan>> {
        let deadline = Instant::now() + OBSERVE_WITHIN;
        loop {
            let observation = probes::observe(&self.client, cluster, 0);
            match verdict::observed(observation) {
                Some(Plan::Batch) => {
                    std::thread::sleep(REJECTED_HOLD);
                    if probes::ready(&self.client, &cluster.nodes[0]) {
                        return Ok(None);
                    }
                    cluster.exclude(0);
                    return Ok(Some(Plan::Batch));
                }
                Some(Plan::Rolling) => return Ok(Some(Plan::Rolling)),
                None if Instant::now() >= deadline => {
                    println!("upgrade-mix observation at the deadline: {observation:?}");
                    return Ok(None);
                }
                None => std::thread::sleep(Duration::from_millis(500)),
            }
        }
    }

    fn check(&mut self, cluster: &Cluster, phase: &str) -> Result<()> {
        probes::converged(&self.client, cluster)?;
        let mut batch = std::mem::take(&mut self.pending);
        batch.extend(probes::submit(
            &self.client,
            cluster,
            &self.keys,
            3 * NODES,
            200,
        )?);
        let (succeeded, tally) = probes::settle(&self.client, cluster, batch)?;
        let ticks = probes::cron_ticks(&self.client, cluster)?;
        let occurrences = self.ledger.cron(&self.client, cluster)?;
        self.ledger.emit(&self.client, cluster, &self.keys)?;
        let audit = self.ledger.settle(&self.client, cluster)?;
        probes::rooms(&self.client, cluster, &mut self.fences)?;
        self.notices.check(&self.client, cluster, phase)?;
        if self.plan == Plan::Rolling {
            probes::no_mismatch(&self.client, cluster)?;
        }
        println!(
            "upgrade-mix {phase}: tasks succeeded={succeeded} {tally}; cron 6s={ticks} {occurrences}; {audit}; rooms fences={:?}",
            self.fences
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests;
