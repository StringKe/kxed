//! C3 Fly 多租户后台：真实 `kxed-example-fly-tenant` 进程上的登录、TOTP、订单 CRUD、行级授权、租户隔离、跨节点 WebSocket 重挂、owner 正常停机与 owner 分区；判据只看 HTTP 响应、Livecell 回执、列表页内容与指标。

pub(crate) mod browser;
mod drain;
pub(crate) mod livecell;
pub(crate) mod notify;
mod partition;
pub(crate) mod recovery;
mod revoke;
pub(crate) mod spawn;
pub(crate) mod tenant;
mod totp;

use crate::protocol::http;
use crate::support::{self, evidence::Evidence};
use anyhow::{bail, ensure, Result};
use spawn::Cluster;
use std::process::Command;
use std::time::Duration;

pub const USAGE: &str = "fly-cluster [host|partition|notify-relay|linux-build]";

/// 不带参数跑本机进程与容器分区两段；分区缺 netfilter 镜像时记 UNKNOWN，整体不算 PASS 但不失败，与 db-outage 的黑洞一致。
pub fn run(args: &[String]) -> Result<()> {
    match args {
        [] => match evidence()? {
            Evidence::Pass => println!("PASS: fly-cluster"),
            Evidence::Unknown(reason) => println!("PASS: fly-cluster host; UNKNOWN: {reason}"),
        },
        [part] if part == "host" => host()?,
        [part] if part == "notify-relay" => notify::run()?,
        [part] if part == "partition" => match partition::evidence()? {
            Evidence::Pass => {}
            Evidence::Unknown(reason) => bail!("fly-cluster partition did not run: {reason}"),
        },
        [part] if part == "linux-build" => {
            partition::linux_build()?;
        }
        _ => bail!("usage: cargo xtask {USAGE}"),
    }
    Ok(())
}

pub fn evidence() -> Result<Evidence> {
    host()?;
    partition::evidence()
}

/// reliability 的 `notify-relay` 步骤：双向 relay 帧在 `LC_VERSION` 不同的节点间被拒收并计数。
pub fn notify_relay_evidence() -> Result<Evidence> {
    notify::evidence()
}

fn host() -> Result<()> {
    if !cfg!(unix) {
        bail!("fly-cluster requires POSIX signals");
    }
    let root = support::workspace_root();
    support::run(Command::new("cargo").current_dir(&root).args([
        "build",
        "--locked",
        "-p",
        "kxed-example-fly-tenant",
    ]))?;
    let binary = support::target_directory(&root)?
        .join("debug")
        .join("kxed-example-fly-tenant");
    for count in [1, 3] {
        let temporary = tempfile::Builder::new()
            .prefix("kxed-fly-cluster-")
            .tempdir()?;
        let password = random_hex::<18>()?;
        let mut env = vec![
            (
                "KXED__FLY_TENANT__SEED_PASSWORD".to_owned(),
                password.clone(),
            ),
            (
                "KXED__FLY__ACCOUNTS__TOTP_KEY".to_owned(),
                random_hex::<32>()?,
            ),
        ];
        if count == 1 {
            env.push(("KXED__LIVECELL__RECOVERY".to_owned(), "true".to_owned()));
        } else {
            env.push((
                "KXED__LIVECELL__FORWARD__GONE_GRACE".to_owned(),
                "500ms".to_owned(),
            ));
        }
        let database = spawn::sqlite_url(temporary.path());
        spawn::seed(&binary, temporary.path(), &database, &env)?;
        let mut cluster = Cluster::start(&binary, temporary.path(), count, database, env)?;
        let result = if count == 1 {
            single(&mut cluster, &password)
        } else {
            three(&mut cluster, &password)
        }
        .and_then(|()| cluster.shutdown());
        if let Err(error) = result {
            cluster.cleanup();
            for log in cluster.logs() {
                eprintln!(
                    "=== {} ===\n{}",
                    log.display(),
                    support::failure_log_tail(&log)
                );
            }
            return Err(error);
        }
    }
    println!("PASS: fly-cluster host");
    Ok(())
}

fn ports(cluster: &Cluster) -> Vec<u16> {
    cluster.nodes.iter().map(|node| node.http).collect()
}

fn single(cluster: &mut Cluster, password: &str) -> Result<()> {
    let label = "C3 N=1";
    wait_ready(cluster, 1)?;
    no_task_storage(cluster, label)?;
    let mut accounts = tenant::run(&ports(cluster), password, label)?;
    recovery::restart_single(cluster, &mut accounts, label)?;
    tenant::check_totals(&mut accounts, label)?;
    tenant::rate_limit(cluster.nodes[0].http, password, label)?;
    println!("{label} PASS");
    Ok(())
}

fn three(cluster: &mut Cluster, password: &str) -> Result<()> {
    let label = "C3 N=3";
    wait_ready(cluster, 3)?;
    no_task_storage(cluster, label)?;
    let ports = ports(cluster);
    let mut accounts = tenant::run(&ports, password, label)?;
    let forwarded = recovery::forwarded_mount(&ports, &mut accounts, label)?;
    recovery::freeze(cluster, &mut accounts, password, label)?;
    drain::sigterm_owner(cluster, &mut accounts, label)?;
    recovery::kill_owner(cluster, &mut accounts, &forwarded, label)?;
    revoke::sign_out_elsewhere(cluster, password, label)?;
    tenant::check_totals(&mut accounts, label)?;
    tenant::rate_limit(ports[1], password, label)?;
    println!("{label} PASS");
    Ok(())
}

/// 进程不配置 `tasks.storage` 也要就绪，工作目录里不出现默认 Task 存储文件，业务库也不被当成 Task 存储打开。
fn no_task_storage(cluster: &Cluster, label: &str) -> Result<()> {
    let unexpected = cluster.unexpected_files()?;
    ensure!(
        unexpected.is_empty(),
        "{label}: fly-tenant created files besides its database and logs: {unexpected:?}"
    );
    let storage = cluster.task_storage()?;
    ensure!(
        storage == "not opened",
        "{label}: fly-tenant opens Task storage {storage:?} without any Task declaration"
    );
    println!("{label} task_storage=unopened");
    Ok(())
}

/// 每个仍在运行的进程都就绪，且集群内每个进程都看到 `live` 个存活成员。
pub fn wait_ready(cluster: &Cluster, live: usize) -> Result<()> {
    let running: Vec<u16> = cluster
        .nodes
        .iter()
        .filter(|node| node.running())
        .map(|node| node.http)
        .collect();
    crate::protocol::retry("fly-tenant readiness", Duration::from_secs(60), || {
        for port in &running {
            let ready = http::request_to("127.0.0.1", *port, "127.0.0.1", "GET", "/readyz", None)?;
            ensure!(ready.status == 200, "node on {port} is not ready");
            if cluster.nodes.len() > 1 {
                let metrics =
                    http::request_to("127.0.0.1", *port, "127.0.0.1", "GET", "/metrics", None)?;
                let text = String::from_utf8(metrics.body)?;
                let seen = text
                    .lines()
                    .find_map(|line| line.strip_prefix("kxed_fabric_live_nodes "))
                    .and_then(|value| value.trim().parse::<f64>().ok());
                ensure!(
                    seen == Some(live as f64),
                    "node on {port} sees {seen:?} live nodes, want {live}"
                );
            }
        }
        Ok(())
    })
}

/// 种子账户的密码与 TOTP 加密密钥每轮随机生成，只经环境变量交给被测进程，同一轮的节点共用一份。
pub(crate) fn random_hex<const N: usize>() -> Result<String> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).map_err(|_| anyhow::anyhow!("system randomness unavailable"))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

#[cfg(test)]
mod tests;
