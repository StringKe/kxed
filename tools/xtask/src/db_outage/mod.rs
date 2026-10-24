//! C4 数据源断连与恢复：真实 full-backend 进程以 `KXED_ENV=external` 连接本轮专用的数据源容器，在 stop、pause 与黑洞下
//! 判定请求有界失败、readiness 按合同翻转、进程存活；数据源回来后不重启即恢复，持久 Task 各自恰好成功一次，session 计数不丢不重，
//! Cron、durable 发布、维护状态、notify、Fly 仪表盘卡片与确定性触发的 504 `task_commit_unknown` 都按各自的恢复判据核对，详见 docs/RELIABILITY.md 的 C4。

mod bounds;
mod cell;
mod client;
mod dashboard;
pub(crate) mod docker;
mod fly;
mod late_commit;
mod ledger;
mod maintenance;
mod notify;
mod observe;
mod outage;
mod reconcile;
mod recovery;
mod run;
mod suspension;
mod wire;

use crate::support;
use crate::support::evidence::Evidence;
use crate::support::idempotent::Tally;
use anyhow::{anyhow, bail, Result};
use cell::run_cell;
use docker::{Kind, Placement};
use outage::Fault;
use std::path::Path;
use std::process::Command;
use std::time::Duration;
use suspension::Suspended;

/// N=3 要等放置面收敛后 `/readyz` 才返回 200。
const STARTUP: Duration = Duration::from_secs(90);
/// 提供 `iptables` 的本地镜像；未设置时黑洞故障不运行，结果记 UNKNOWN。
const NETFILTER_IMAGE: &str = "KXED_DB_OUTAGE_NETFILTER_IMAGE";

/// `tasks_on_sql` 决定故障主体：SQL 格子里 SeaORM 与 Task 共用 SQL 容器，Redis 承载 session 与共享限流；
/// KV 格子里 Task、session 与共享限流共用 Redis/Valkey，SeaORM 连 PostgreSQL。
/// `fly` 的格子在 full-backend 之后再让 fly-tenant 连同一种 SQL 库跑三种故障，`dashboard` 的格子再让 Fly 仪表盘 fixture 的卡片库跑三种故障。
struct Cell {
    name: &'static str,
    sql: Kind,
    kv: Kind,
    tasks_on_sql: bool,
    fly: bool,
    dashboard: bool,
}

const CELLS: [Cell; 5] = [
    Cell {
        name: "pg",
        sql: Kind::Postgres,
        kv: Kind::Redis,
        tasks_on_sql: true,
        fly: true,
        dashboard: true,
    },
    Cell {
        name: "mysql",
        sql: Kind::Mysql,
        kv: Kind::Redis,
        tasks_on_sql: true,
        fly: true,
        dashboard: true,
    },
    Cell {
        name: "tidb",
        sql: Kind::Tidb,
        kv: Kind::Redis,
        tasks_on_sql: true,
        fly: true,
        dashboard: false,
    },
    Cell {
        name: "redis",
        sql: Kind::Postgres,
        kv: Kind::Redis,
        tasks_on_sql: false,
        fly: false,
        dashboard: false,
    },
    Cell {
        name: "valkey",
        sql: Kind::Postgres,
        kv: Kind::Valkey,
        tasks_on_sql: false,
        fly: false,
        dashboard: false,
    },
];

/// 不带参数时跑全部格子；带格子名时只跑这些，用于单独复现某个后端。
pub fn run(names: &[String]) -> Result<()> {
    match evidence(names)? {
        Evidence::Pass => {
            println!("PASS: db-outage");
            Ok(())
        }
        Evidence::Unknown(reason) => bail!("UNKNOWN: db-outage: {reason}"),
    }
}

/// 只有 postgres 格子构造 504 判据，其他格子单跑时不要求它。
/// 黑洞缺镜像，或 504 `task_commit_unknown` 按原键重提的判据一次也没有走到（landed 与 replaced 都为 0）时返回 Unknown：整体结论不能算 PASS。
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
    let dashboard_binary = match selected.iter().any(|cell| cell.dashboard) {
        true => Some(dashboard::build()?),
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
    let commit_unknown_runs = selected
        .iter()
        .any(|cell| cell.tasks_on_sql && cell.sql == Kind::Postgres);
    let backend = |cell: &Cell| -> Result<Tally> {
        let counted = run_counts(&binary, cell, netfilter.as_deref(), &placement)?;
        if let (true, Some(fly_binary)) = (cell.fly, &fly_binary) {
            run_fly(fly_binary, cell, netfilter.as_deref(), &placement)?;
        }
        if let (true, Some(binary)) = (cell.dashboard, &dashboard_binary) {
            combos(cell, netfilter.as_deref(), |count, fault| {
                dashboard::run(binary, cell.sql, count, fault, &placement)
                    .map(|()| Tally::default())
            })?;
        }
        Ok(counted)
    };
    let mut tally = Tally::default();
    for cell in selected {
        let counted = match backend(cell) {
            Err(error) if error.downcast_ref::<Suspended>().is_some() => {
                return Ok(Evidence::Unknown(format!("{error:#}")));
            }
            counted => counted?,
        };
        tally.landed += counted.landed;
        tally.replaced += counted.replaced;
    }
    println!("C4 {tally}");
    Ok(match (netfilter, tally.landed + tally.replaced) {
        (None, _) => Evidence::Unknown(format!("blackhole needs {NETFILTER_IMAGE}")),
        (Some(_), 0) if commit_unknown_runs => Evidence::Unknown(
            "task_commit_unknown was never triggered (landed=0 replaced=0), so resubmitting under the original key was not exercised".to_owned(),
        ),
        (Some(_), _) => Evidence::Pass,
    })
}

fn run_counts(
    binary: &Path,
    cell: &Cell,
    netfilter: Option<&str>,
    placement: &Placement,
) -> Result<Tally> {
    combos(cell, netfilter, |count, fault| {
        run_cell(binary, cell, count, fault, placement)
    })
}

fn run_fly(
    binary: &Path,
    cell: &Cell,
    netfilter: Option<&str>,
    placement: &Placement,
) -> Result<Tally> {
    combos(cell, netfilter, |count, fault| {
        fly::run(binary, cell.sql, count, fault, placement).map(|()| Tally::default())
    })
}

/// 每个进程数与故障组合各有自己的容器、端口、临时目录与密钥，互不共享状态，所以同时运行。
fn combos(
    cell: &Cell,
    netfilter: Option<&str>,
    run: impl Fn(usize, Fault<'_>) -> Result<Tally> + Sync,
) -> Result<Tally> {
    let mut faults = vec![Fault::Stop, Fault::Pause];
    match netfilter {
        Some(image) => faults.push(Fault::Blackhole(image)),
        None => println!(
            "C4 {} blackhole UNKNOWN: {NETFILTER_IMAGE} is not set",
            cell.name
        ),
    }
    let run = &run;
    let results: Vec<Result<Tally>> = std::thread::scope(|scope| {
        let handles: Vec<_> = [1, 3]
            .into_iter()
            .flat_map(|count| faults.iter().map(move |fault| (count, *fault)))
            .map(|(count, fault)| scope.spawn(move || suspension::guard(|| run(count, fault))))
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
    let (counted, failed): (Vec<_>, Vec<_>) = results.into_iter().partition(Result::is_ok);
    // 真实失败优先于主机休眠造成的 UNKNOWN 报出。
    let (suspended, real): (Vec<_>, Vec<_>) = failed
        .into_iter()
        .filter_map(Result::err)
        .partition(|error| error.downcast_ref::<Suspended>().is_some());
    let mut errors = real.into_iter().chain(suspended);
    let Some(first) = errors.next() else {
        let mut total = Tally::default();
        for tally in counted.into_iter().flatten() {
            total.landed += tally.landed;
            total.replaced += tally.replaced;
        }
        return Ok(total);
    };
    for other in errors {
        eprintln!("{other:?}");
    }
    Err(first)
}
