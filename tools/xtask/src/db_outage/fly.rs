//! C4 的 fly-tenant 格：业务库同时承载账户、cookie session、认证记录与订单，进程在本机运行、连本轮专用的库容器。
//! 故障期间已登录的首屏、登录、保存与撤销过的 cookie 都在请求上限内以 503 有界失败，`/readyz` 转 503，进程存活；
//! 库回来后不重启即恢复：同一 cookie 照常读写，故障中发出的保存按同一事件重放只落一行，撤销过的 cookie 仍被拒绝。最后跑维护状态一步，控制行在业务库里。

use super::bounds;
use super::docker::{Container, Kind, Placement};
use super::maintenance::{Control, Step};
use super::outage::Fault;
use crate::fly_cluster::browser::Browser;
use crate::fly_cluster::livecell::{self, Page};
use crate::fly_cluster::spawn::{self, Cluster};
use crate::fly_cluster::tenant::{create, list, occurrences, order_fields};
use crate::fly_cluster::wait_ready;
use crate::protocol::http::Response;
use crate::support;
use anyhow::{bail, ensure, Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

const SAVE: &str = "$resource.save";
const CREATE: &str = "/t/acme/orders/create";
const HOME: &str = "/t/acme";
const REFRESH: &str = "$dashboard.refresh";
const POLL: Duration = Duration::from_millis(250);

pub fn build() -> Result<PathBuf> {
    let root = support::workspace_root();
    support::run(Command::new("cargo").current_dir(&root).args([
        "build",
        "--locked",
        "-p",
        "kxed-example-fly-tenant",
    ]))?;
    Ok(support::target_directory(&root)?
        .join("debug")
        .join("kxed-example-fly-tenant"))
}

pub fn run(
    binary: &Path,
    kind: Kind,
    count: usize,
    fault: Fault<'_>,
    placement: &Placement,
) -> Result<()> {
    let mut store = Container::start(kind, placement)?;
    let temporary = tempfile::Builder::new()
        .prefix("kxed-db-outage-fly-")
        .tempdir()?;
    let password = support::random_hex(18)?;
    // local overlay 的 WAL 只接受 SQLite 地址，按部署方式以 production 运行；进程绑在回环上，明文 HTTP 由客户端自己带 cookie。
    let env = vec![
        ("KXED_ENV".to_owned(), "production".to_owned()),
        (
            "KXED__SECURITY__TRUSTED_PROXY__POLICY".to_owned(),
            "peer".to_owned(),
        ),
        (
            "KXED__FLY_TENANT__SEED_PASSWORD".to_owned(),
            password.clone(),
        ),
        (
            "KXED__FLY__ACCOUNTS__TOTP_KEY".to_owned(),
            support::random_hex(32)?,
        ),
        (
            "KXED__LIVECELL__FORWARD__GONE_GRACE".to_owned(),
            "500ms".to_owned(),
        ),
        (
            "KXED__SERVER__HTTP__HANDLER_TIMEOUT".to_owned(),
            format!("{}s", bounds::HANDLER_TIMEOUT.as_secs()),
        ),
        (
            "KXED__DATABASE__HEALTH_CHECK_INTERVAL".to_owned(),
            "1s".to_owned(),
        ),
    ];
    spawn::seed(binary, temporary.path(), &store.url(), &env)?;
    let mut command_env = env.clone();
    command_env.push(("KXED__DATABASE__URL".to_owned(), store.url()));
    let control = Control {
        binary: binary.to_path_buf(),
        directory: temporary.path().to_path_buf(),
        env: command_env,
    };
    let mut cluster = Cluster::start(binary, temporary.path(), count, store.url(), env)?;
    let label = format!("fly-{} N={count} {}", kind.name(), fault.name());
    // 停机以 0 退出也是判据：库停过又恢复之后，关池不能卡在连接池的后台重连上。
    let result = scenario(&mut cluster, &store, fault, &password, &label, &control)
        .and_then(|()| cluster.shutdown());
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
    store.remove()
}

fn scenario(
    cluster: &mut Cluster,
    store: &Container,
    fault: Fault<'_>,
    password: &str,
    label: &str,
    control: &Control,
) -> Result<()> {
    let count = cluster.nodes.len();
    wait_ready(cluster, count)?;
    let ports: Vec<u16> = cluster.nodes.iter().map(|node| node.http).collect();
    let mut alice = Browser::new(ports[0]);
    alice.sign_in("alice", password, None, "acme")?;
    create(&mut alice, "acme", "C4-BEFORE", "Before the outage")?;
    let mut carol = Browser::new(ports[count - 1]);
    carol.sign_in("carol", password, None, "globex")?;
    let revoked = carol.clone();
    let logout = carol.submit("/account/profile", "/account/logout", &[])?;
    ensure!(
        logout.status == 303,
        "carol logout returned {}",
        logout.status
    );
    ensure!(
        !signed_in(&mut revoked.clone(), "globex")?,
        "carol's cookie still works after logout"
    );
    let (held, _) = livecell::mount(&mut alice, CREATE)?;
    let fields = order_fields("C4-DURING", "Saved across the outage");
    let save = held.event("c4-save", &fields, Some(SAVE));

    let (home, _) = livecell::mount(&mut alice, HOME)?;
    let refresh = home.event("c4-refresh", &[], Some(REFRESH));

    fault.inject(store)?;
    let injected = Instant::now();
    let mut worst = Duration::ZERO;
    for port in &ports {
        alice.port = *port;
        worst = worst.max(refused(&mut alice, "GET", "/t/acme/orders", fault)?);
        let mut stale = revoked.clone();
        stale.port = *port;
        worst = worst.max(refused(&mut stale, "GET", "/t/globex/orders", fault)?);
        // 登录表单要先在 cookie session 里放 CSRF，取不到表单就登录不了。
        let mut fresh = Browser::new(*port);
        worst = worst.max(refused(&mut fresh, "GET", "/account/login", fault)?);
    }
    alice.port = ports[0];
    worst = worst.max(refused(&mut alice, "SAVE", &save, fault)?);
    readiness(&ports, 503, injected, bounds::readiness(store.kind))?;
    alice.port = ports[0];
    worst = worst.max(refused(&mut alice, "SAVE", &refresh, fault)?);
    ensure_alive(cluster)?;
    println!(
        "C4 {label} down max_latency={}ms bound={}ms readyz=503",
        worst.as_millis(),
        bounds::request().as_millis()
    );

    let backlog = fault.retransmit_backlog(injected.elapsed());
    fault.clear(store)?;
    let restored = Instant::now();
    readiness(
        &ports,
        200,
        restored,
        bounds::recovery(store.kind) + backlog,
    )?;
    let html = crate::protocol::retry(
        "alice's list after the outage",
        bounds::recovery(store.kind) + backlog,
        || list(&mut alice, "acme"),
    )?;
    ensure!(
        occurrences(&html, "C4-BEFORE") == 1,
        "alice's cookie lost the order after the outage"
    );
    resave(&mut alice, &held, &save)?;
    ensure!(
        !signed_in(&mut revoked.clone(), "globex")?,
        "carol's revoked cookie works again after the outage"
    );
    let mut bob = Browser::new(ports[count - 1]);
    bob.sign_in("bob", password, None, "acme")?;
    create(&mut bob, "acme", "C4-AFTER", "After the outage")?;
    let html = list(&mut alice, "acme")?;
    for reference in ["C4-BEFORE", "C4-DURING", "C4-AFTER"] {
        ensure!(
            occurrences(&html, reference) == 1,
            "{reference} appears {} times",
            occurrences(&html, reference)
        );
    }
    ensure_alive(cluster)?;
    println!(
        "C4 {label} PASS recovered={}ms cookie=kept revoked=still-rejected save-replay=once",
        restored.elapsed().as_millis()
    );
    let step_label = format!("C4 {label}");
    let step = Step {
        label: &step_label,
        control,
        ports: ports.clone(),
        path: "/account/login",
    };
    step.run(store, fault, |bound| match bound {
        Some(bound) => readiness(&ports, 200, Instant::now(), bound),
        None => ensure_alive(cluster),
    })
}

/// 故障期间的请求必须在上限内以 503 结束；冻结与黑洞时连接不报错，还允许等到 handler 期限的 504。
fn refused(
    browser: &mut Browser,
    method: &str,
    target: &str,
    fault: Fault<'_>,
) -> Result<Duration> {
    let started = Instant::now();
    let response = match method {
        "SAVE" => browser.livecell(target),
        _ => browser.get(target),
    };
    let elapsed = started.elapsed();
    let status = response.as_ref().map(|response| response.status).ok();
    let bounded = elapsed <= bounds::request();
    let expected = match status {
        Some(503) => true,
        Some(504) => fault.hangs(),
        _ => false,
    };
    ensure!(
        bounded && expected,
        "{method} {} on {} answered {status:?} after {}ms: {}",
        if method == "SAVE" {
            "/_livecell"
        } else {
            target
        },
        browser.port,
        elapsed.as_millis(),
        response
            .map(|response| body(&response))
            .unwrap_or_else(|error| format!("{error:#}"))
    );
    Ok(elapsed)
}

/// 故障中那次保存的结局不确定；同一 page 与 `event_id` 重放只能落一行。
fn resave(alice: &mut Browser, held: &Page, save: &str) -> Result<()> {
    let reply = crate::protocol::retry(
        "saving the held page after the outage",
        Duration::from_secs(20),
        || {
            let response = alice.livecell(save)?;
            ensure!(
                response.status == 200,
                "save returned {}: {}",
                response.status,
                body(&response)
            );
            let reply = livecell::reply(&response.body, "c4-save")?;
            ensure!(!livecell::failed(&reply), "save failed: {reply}");
            Ok(reply)
        },
    )?;
    ensure!(
        !livecell::has_remount(&reply),
        "the held page {} needs a remount after the outage: {reply}",
        held.token
    );
    Ok(())
}

fn signed_in(browser: &mut Browser, tenant: &str) -> Result<bool> {
    let response = browser.get(&format!("/t/{tenant}/orders"))?;
    Ok(response.status == 200)
}

fn readiness(ports: &[u16], expected: u16, since: Instant, bound: Duration) -> Result<()> {
    loop {
        let states: Vec<Option<u16>> = ports
            .iter()
            .map(|port| {
                crate::protocol::http::request_to(
                    "127.0.0.1",
                    *port,
                    "127.0.0.1",
                    "GET",
                    "/readyz",
                    None,
                )
                .ok()
                .map(|response| response.status)
            })
            .collect();
        if states.iter().all(|state| *state == Some(expected)) {
            return Ok(());
        }
        if since.elapsed() > bound {
            bail!(
                "readiness {states:?} did not become {expected} within {}ms",
                bound.as_millis()
            );
        }
        std::thread::sleep(POLL);
    }
}

pub(super) fn ensure_alive(cluster: &mut Cluster) -> Result<()> {
    for (index, node) in cluster.nodes.iter_mut().enumerate() {
        let status = node.exited().with_context(|| format!("node {index}"))?;
        if let Some(status) = status {
            bail!("node {index} exited with {status}");
        }
    }
    Ok(())
}

pub(super) fn body(response: &Response) -> String {
    String::from_utf8_lossy(&response.body)
        .chars()
        .take(300)
        .collect()
}
