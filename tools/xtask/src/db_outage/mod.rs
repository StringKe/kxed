//! C4 数据源断连与恢复：真实 full-backend 进程以 `KXED_ENV=external` 连接本轮专用的数据源容器，在 stop、pause 与黑洞下
//! 判定请求有界失败、readiness 按合同翻转、进程存活；数据源回来后不重启即恢复，持久 Task 各自恰好成功一次，session 计数不丢不重，
//! Cron 继续接纳且每个 occurrence 只有一个 Task，带 key 的 durable 发布按原 key 重发后每个订阅者恰好一行业务写入。

mod bounds;
mod client;
mod docker;
mod fly;
mod ledger;
mod observe;
mod outage;
mod reconcile;
mod recovery;
mod run;
mod wire;

use crate::rooms_cluster::{session_key, spawn::Cluster};
use crate::support::evidence::Evidence;
use crate::support::{self, idempotent::Keys, jwt::Signer, process::stop_cleanly};
use anyhow::{anyhow, bail, Result};
use client::{Client, Visits};
use docker::{Container, Kind, Placement};
use ledger::Ledger;
use outage::Fault;
use run::Run;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

/// N=3 要等放置面收敛后 `/readyz` 才返回 200。
const STARTUP: Duration = Duration::from_secs(90);
/// 提供 `iptables` 的本地镜像；未设置时黑洞故障不运行，结果记 UNKNOWN。
const NETFILTER_IMAGE: &str = "KXED_DB_OUTAGE_NETFILTER_IMAGE";

/// `tasks_on_sql` 决定故障主体：SQL 格子里 SeaORM 与 Task 共用 SQL 容器，Redis 承载 session 与共享限流；
/// KV 格子里 Task、session 与共享限流共用 Redis/Valkey，SeaORM 连 PostgreSQL。
/// `fly` 的格子在 full-backend 之后再让 fly-tenant 连同一种 SQL 库跑三种故障。
struct Cell {
    name: &'static str,
    sql: Kind,
    kv: Kind,
    tasks_on_sql: bool,
    fly: bool,
}

const CELLS: [Cell; 5] = [
    Cell {
        name: "pg",
        sql: Kind::Postgres,
        kv: Kind::Redis,
        tasks_on_sql: true,
        fly: true,
    },
    Cell {
        name: "mysql",
        sql: Kind::Mysql,
        kv: Kind::Redis,
        tasks_on_sql: true,
        fly: true,
    },
    Cell {
        name: "tidb",
        sql: Kind::Tidb,
        kv: Kind::Redis,
        tasks_on_sql: true,
        fly: false,
    },
    Cell {
        name: "redis",
        sql: Kind::Postgres,
        kv: Kind::Redis,
        tasks_on_sql: false,
        fly: false,
    },
    Cell {
        name: "valkey",
        sql: Kind::Postgres,
        kv: Kind::Valkey,
        tasks_on_sql: false,
        fly: false,
    },
];

/// 不带参数时跑全部格子；带格子名时只跑这些，用于单独复现某个后端。
pub fn run(names: &[String]) -> Result<()> {
    match evidence(names)? {
        Evidence::Pass => println!("PASS: db-outage"),
        Evidence::Unknown(reason) => println!("PASS: db-outage stop/pause; UNKNOWN: {reason}"),
    }
    Ok(())
}

/// stop 与 pause 跑过而黑洞缺镜像时返回 Unknown：整体结论不能算 PASS。
pub fn evidence(names: &[String]) -> Result<Evidence> {
    if !cfg!(unix) {
        bail!("db-outage requires POSIX signals");
    }
    for name in names {
        if !CELLS.iter().any(|cell| cell.name == name) {
            bail!("unknown db-outage cell {name}");
        }
    }
    let selected: Vec<&Cell> = CELLS
        .iter()
        .filter(|cell| names.is_empty() || names.iter().any(|name| name == cell.name))
        .collect();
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
    let fly_binary = match selected.iter().any(|cell| cell.fly) {
        true => Some(fly::build()?),
        false => None,
    };
    let netfilter = std::env::var(NETFILTER_IMAGE)
        .ok()
        .filter(|image| !image.is_empty());
    if let Some(image) = &netfilter {
        support::require_images(&[(image, "docker compose --profile tools build netfilter")])?;
    }
    let placement = Placement::from_env()?;
    println!("C4 data sources via {}", placement.describe());
    for cell in selected {
        run_counts(&binary, cell, netfilter.as_deref(), &placement)?;
        if let (true, Some(fly_binary)) = (cell.fly, &fly_binary) {
            run_fly(fly_binary, cell, netfilter.as_deref(), &placement)?;
        }
    }
    Ok(match netfilter {
        Some(_) => Evidence::Pass,
        None => Evidence::Unknown(format!("blackhole needs {NETFILTER_IMAGE}")),
    })
}

fn run_counts(
    binary: &Path,
    cell: &Cell,
    netfilter: Option<&str>,
    placement: &Placement,
) -> Result<()> {
    combos(cell, netfilter, |count, fault| {
        run_cell(binary, cell, count, fault, placement)
    })
}

fn run_fly(
    binary: &Path,
    cell: &Cell,
    netfilter: Option<&str>,
    placement: &Placement,
) -> Result<()> {
    combos(cell, netfilter, |count, fault| {
        fly::run(binary, cell.sql, count, fault, placement)
    })
}

/// 每个进程数与故障组合各有自己的容器、端口、临时目录与密钥，互不共享状态，所以同时运行。
fn combos(
    cell: &Cell,
    netfilter: Option<&str>,
    run: impl Fn(usize, Fault<'_>) -> Result<()> + Sync,
) -> Result<()> {
    let mut faults = vec![Fault::Stop, Fault::Pause];
    match netfilter {
        Some(image) => faults.push(Fault::Blackhole(image)),
        None => println!(
            "C4 {} blackhole UNKNOWN: {NETFILTER_IMAGE} is not set",
            cell.name
        ),
    }
    let run = &run;
    let results: Vec<Result<()>> = std::thread::scope(|scope| {
        let handles: Vec<_> = [1, 3]
            .into_iter()
            .flat_map(|count| faults.iter().map(move |fault| (count, *fault)))
            .map(|(count, fault)| scope.spawn(move || run(count, fault)))
            .collect();
        handles
            .into_iter()
            .map(|handle| {
                handle
                    .join()
                    .unwrap_or_else(|_| Err(anyhow!("C4 {} thread panicked", cell.name)))
            })
            .collect()
    });
    let mut errors = results.into_iter().filter_map(Result::err);
    let Some(first) = errors.next() else {
        return Ok(());
    };
    for other in errors {
        eprintln!("{other:?}");
    }
    Err(first)
}

/// 每个格子、进程数与故障组合都用新容器，schema 由进程启动时重新建立；容器由 guard 在任何退出路径上删除。
fn run_cell(
    binary: &Path,
    cell: &Cell,
    count: usize,
    fault: Fault<'_>,
    placement: &Placement,
) -> Result<()> {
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
            "KXED__SESSION__COOKIE__PROTECTION__KEY_BASE64".to_owned(),
            session_key()?,
        ),
        ("KXED__DATABASE__URL".to_owned(), sql.url()),
        ("KXED__REDIS__URL".to_owned(), kv.plugin_url()),
        ("KXED__TASKS__STORAGE__URL".to_owned(), tasks),
    ];
    env.extend(bounds::overrides());
    let mut cluster = Cluster::start(binary, temporary.path(), count, env)?;
    let label = format!("{} N={count}", cell.name);
    let stores = Stores { sql: &sql, kv: &kv };
    let result = scenario(cell, &label, &signer, &mut cluster, &stores, fault)
        .and_then(|()| shutdown(&mut cluster));
    if let Err(error) = result {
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
    sql.remove()?;
    kv.remove()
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
    fault: Fault<'_>,
) -> Result<()> {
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
    run.outage(primary, fault)?;
    if cell.tasks_on_sql && matches!(fault, Fault::Stop) {
        run.outage(stores.kv, Fault::Stop)?;
    }
    Ok(())
}

fn shutdown(cluster: &mut Cluster) -> Result<()> {
    for node in &mut cluster.nodes {
        if let Some(child) = node.child() {
            stop_cleanly(child, Duration::from_secs(20))?;
        }
    }
    Ok(())
}
