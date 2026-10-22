//! 一个格子、进程数与故障组合的完整运行：起容器与进程，依次跑故障、维护状态、确定性的提交未知与 notify 各一步。

use super::client::{Client, Visits};
use super::docker::{Container, Kind, Placement};
use super::ledger::Ledger;
use super::maintenance::Control;
use super::notify::SUBJECT;
use super::outage::Fault;
use super::run::Run;
use super::{bounds, Cell, STARTUP};
use crate::rooms_cluster::{session_key, spawn::Cluster};
use crate::support::idempotent::{Keys, Tally};
use crate::support::{self, jwt::Signer, process::stop_cleanly};
use anyhow::{anyhow, Result};
use std::path::Path;
use std::time::{Duration, Instant};

/// 每个格子、进程数与故障组合都用新容器，schema 由进程启动时重新建立；容器由 guard 在任何退出路径上删除。
pub(super) fn run_cell(
    binary: &Path,
    cell: &Cell,
    count: usize,
    fault: Fault<'_>,
    placement: &Placement,
) -> Result<Tally> {
    let (sql, kv) = std::thread::scope(|scope| {
        let kv = scope.spawn(|| Container::start(cell.kv, placement));
        (Container::start(cell.sql, placement), kv.join())
    });
    let kv = kv.map_err(|_| anyhow!("{} container start panicked", cell.kv.name()))?;
    let (mut sql, mut kv) = (sql?, kv?);
    let tasks = if cell.tasks_on_sql {
        sql.url()
    } else {
        kv.url()
    };
    let temporary = tempfile::Builder::new()
        .prefix("kxed-db-outage-")
        .tempdir()?;
    let (signer, key) = Signer::random()?;
    let mut env = vec![
        ("KXED_ENV".to_owned(), "external".to_owned()),
        ("KXED__AUTH__JWT__SECRET".to_owned(), key),
        (
            "KXED__SESSION__COOKIE__PROTECTION__KEY".to_owned(),
            session_key()?,
        ),
        ("KXED__DATABASE__URL".to_owned(), sql.url()),
        ("KXED__REDIS__URL".to_owned(), kv.plugin_url()),
        ("KXED__TASKS__STORAGE__URL".to_owned(), tasks),
    ];
    env.extend(bounds::overrides());
    env.extend(bounds::notify_overrides());
    let control = Control {
        binary: binary.to_path_buf(),
        directory: temporary.path().to_path_buf(),
        env: env.clone(),
    };
    let mut cluster = Cluster::start(binary, temporary.path(), count, env)?;
    let label = format!("{} N={count}", cell.name);
    let stores = Stores { sql: &sql, kv: &kv };
    let result = scenario(
        cell,
        &label,
        &signer,
        &mut cluster,
        &stores,
        &control,
        fault,
    )
    .and_then(|tally| shutdown(&mut cluster).map(|()| tally));
    let tally = match result {
        Ok(tally) => tally,
        Err(error) => {
            cluster.cleanup();
            for log in cluster.logs() {
                eprintln!(
                    "=== C4 {label} {} ===\n{}",
                    log.display(),
                    support::failure_log_tail(&log)
                );
            }
            return Err(error.context(format!("C4 {label}")));
        }
    };
    sql.remove()?;
    kv.remove()?;
    Ok(tally)
}

struct Stores<'a> {
    sql: &'a Container,
    kv: &'a Container,
}

fn scenario(
    cell: &Cell,
    label: &str,
    signer: &Signer,
    cluster: &mut Cluster,
    stores: &Stores<'_>,
    control: &Control,
    fault: Fault<'_>,
) -> Result<Tally> {
    let mut run = Run {
        label: label.to_owned(),
        client: Client::new(&signer.operator()?),
        keys: Keys::new("db-outage")?,
        visits: Visits::default(),
        ledger: Ledger::default(),
        cluster,
    };
    run.wait_readiness(200, Instant::now(), STARTUP)?;
    run.baseline()?;
    run.start_ticks(STARTUP)?;
    let primary = if cell.tasks_on_sql {
        stores.sql
    } else {
        stores.kv
    };
    let mut tally = run.outage(primary, fault)?;
    run.maintenance(primary, fault, control)?;
    if cell.tasks_on_sql && matches!(stores.sql.kind, Kind::Postgres | Kind::Mysql) {
        run.notify_outage(stores.sql, fault, &signer.user(SUBJECT)?)?;
    }
    if cell.tasks_on_sql && stores.sql.kind == Kind::Postgres {
        let late = match fault {
            Fault::Stop => Some(run.late_commit(stores.sql)?),
            Fault::Blackhole(image) => Some(run.reply_loss(stores.sql, image)?),
            Fault::Pause => None,
        };
        let late = late.unwrap_or_default();
        tally.landed += late.landed;
        tally.replaced += late.replaced;
    }
    if cell.tasks_on_sql && matches!(fault, Fault::Stop) {
        run.outage(stores.kv, Fault::Stop)?;
    }
    Ok(tally)
}

fn shutdown(cluster: &mut Cluster) -> Result<()> {
    for node in &mut cluster.nodes {
        if let Some(child) = node.child() {
            stop_cleanly(child, Duration::from_secs(20))?;
        }
    }
    Ok(())
}
