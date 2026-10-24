//! C4 的 Fly 仪表盘格：fixture `tools/xtask/tests/fixtures/fly-dashboard` 的账户与 session 在临时目录的 SQLite 里，
//! 首页卡片只读本轮专用库容器上的具名连接 `reports`。卡片库故障期间首页照常出页，刷新时每块卡片带 `data-state="error"`，
//! 卡片多于并发上限的一轮在整轮期限加余量内回执，单块重试在单卡期限加余量内回执；库回来后不重启即取到读数。

use super::bounds;
use super::docker::{Container, Kind, Placement};
use super::fly::{body, ensure_alive};
use super::outage::Fault;
use crate::fly_cluster::browser::{expect_redirect, Browser};
use crate::fly_cluster::livecell::{self, Page};
use crate::fly_cluster::spawn::Cluster;
use crate::fly_cluster::wait_ready;
use crate::support;
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const PACKAGE: &str = "kxed-fly-dashboard";
const HOME: &str = "/t/acme";
const REFRESH: &str = "$dashboard.refresh";
const RETRY: &str = "$dashboard.retry";
/// `plugins/livecell/fly/src/dashboard/page.rs` 的 `WIDGET_LOAD_TIMEOUT` 与 `WIDGET_ROUND_TIMEOUT`；
/// Livecell 缺省 `command_timeout` 20s 的一半不小于整轮期限，Panel 不再压低它。
const LOAD_TIMEOUT: Duration = Duration::from_secs(5);
const ROUND_TIMEOUT: Duration = Duration::from_secs(10);
/// 回执渲染与回环往返的余量，与 `bounds::request` 在 handler 期限之上留的相同。
const MARGIN: Duration = Duration::from_secs(2);
const ERROR_STATE: &str = "data-state=\"error\"";
const LOADING_STATE: &str = "data-state=\"loading\"";

pub fn build() -> Result<PathBuf> {
    let root = support::workspace_root();
    support::run(
        Command::new("cargo")
            .current_dir(&root)
            .args(["build", "--locked", "-p", PACKAGE]),
    )?;
    Ok(support::target_directory(&root)?
        .join("debug")
        .join(PACKAGE))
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
        .prefix("kxed-db-outage-dashboard-")
        .tempdir()?;
    let password = support::random_hex(18)?;
    let accounts = format!(
        "sqlite://{}?mode=rwc",
        temporary.path().join("accounts.sqlite").display()
    );
    // 账户库是 SQLite，N=3 共用一个文件要 WAL；local overlay 不随 production 读入，所以在这里显式打开。
    let env = vec![
        ("KXED_ENV".to_owned(), "production".to_owned()),
        (
            "KXED__DATABASE__SQLITE_JOURNAL_MODE".to_owned(),
            "wal".to_owned(),
        ),
        (
            "KXED__DATABASE__CONNECTIONS__REPORTS__URL".to_owned(),
            store.url(),
        ),
        (
            "KXED__FLY__ACCOUNTS__TOTP_KEY".to_owned(),
            support::random_hex(32)?,
        ),
    ];
    seed(binary, temporary.path(), &accounts, &env, &password)?;
    let mut cluster = Cluster::start(binary, temporary.path(), count, accounts, env)?;
    let label = format!("fly-dashboard-{} N={count} {}", kind.name(), fault.name());
    let result =
        scenario(&mut cluster, &store, fault, &password, &label).and_then(|()| cluster.shutdown());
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

/// 用应用自带的运维命令建表、建租户与账户；`fly user create` 从 stdin 第一行读密码。
fn seed(
    binary: &Path,
    directory: &Path,
    accounts: &str,
    env: &[(String, String)],
    password: &str,
) -> Result<()> {
    let steps: [(&[&str], Option<&str>); 4] = [
        (&["migrate", "up"], None),
        (&["fly", "tenant", "create", "acme", "Acme"], None),
        (&["fly", "user", "create", "alice"], Some(password)),
        (
            &["fly", "member", "add", "acme", "alice", "--role", "admin"],
            None,
        ),
    ];
    for (args, input) in steps {
        let mut command = Command::new(binary);
        command
            .current_dir(directory)
            .env_clear()
            .env("KXED__DATABASE__URL", accounts)
            .envs(env.iter().cloned())
            .args(args);
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command
            .spawn()
            .with_context(|| format!("could not launch {}", binary.display()))?;
        if let (Some(line), Some(mut stdin)) = (input, child.stdin.take()) {
            writeln!(stdin, "{line}")?;
        }
        let output = child.wait_with_output()?;
        ensure!(
            output.status.success(),
            "{} {} failed: {}",
            binary.display(),
            args.join(" "),
            String::from_utf8_lossy(&output.stderr)
        );
    }
    Ok(())
}

fn scenario(
    cluster: &mut Cluster,
    store: &Container,
    fault: Fault<'_>,
    password: &str,
    label: &str,
) -> Result<()> {
    let count = cluster.nodes.len();
    wait_ready(cluster, count)?;
    let ports: Vec<u16> = cluster.nodes.iter().map(|node| node.http).collect();
    let mut alice = Browser::new(ports[0]);
    let login = alice.login("alice", password)?;
    expect_redirect(&login, HOME, "alice login")?;
    let (mut warm, _) = livecell::mount(&mut alice, HOME)?;
    let (_, before) = event(&mut alice, &mut warm, "before", REFRESH, None)?;
    ensure!(
        errors(&before) == 0,
        "{} cards failed before the outage: {before}",
        errors(&before)
    );

    fault.inject(store)?;
    let injected = Instant::now();
    // 取到过读数的卡片在读取失败时只标过期、保留读数，所以错误态要在故障中新进入的页面上看。
    let mut opened = String::new();
    for port in ports.iter().rev() {
        alice.port = *port;
        let started = Instant::now();
        let (status, html) = alice.get_text(HOME)?;
        let elapsed = started.elapsed();
        ensure!(
            status == 200 && elapsed <= bounds::request(),
            "GET {HOME} on {port} answered {status} after {}ms",
            elapsed.as_millis()
        );
        ensure!(
            html.contains(LOADING_STATE),
            "GET {HOME} on {port} did not open with loading cards"
        );
        opened = html;
    }
    // 卡片数只由 fixture 决定（`WIDGET_LOAD_CONCURRENCY` 加 2），这里按首屏的加载中卡片数取。
    let cards = opened.matches(LOADING_STATE).count();
    let mut home = livecell::parse_page(HOME, &opened)?;
    let (round, reply) = event(&mut alice, &mut home, "refresh", REFRESH, None)?;
    ensure!(
        errors(&reply) == cards,
        "refresh during the outage showed {} of {cards} cards as failed: {reply}",
        errors(&reply)
    );
    ensure!(
        round <= ROUND_TIMEOUT + MARGIN,
        "refresh of {cards} cards took {}ms, bound {}ms",
        round.as_millis(),
        (ROUND_TIMEOUT + MARGIN).as_millis()
    );
    let retry = json!([0]);
    let (single, reply) = event(&mut alice, &mut home, "retry", RETRY, Some(retry))?;
    ensure!(
        errors(&reply) >= 1,
        "retrying one card during the outage did not show it as failed: {reply}"
    );
    ensure!(
        single <= LOAD_TIMEOUT + MARGIN,
        "retrying one card took {}ms, bound {}ms",
        single.as_millis(),
        (LOAD_TIMEOUT + MARGIN).as_millis()
    );
    ensure_alive(cluster)?;
    println!(
        "C4 {label} down refresh={}ms retry={}ms cards={cards} error_cards={cards}",
        round.as_millis(),
        single.as_millis()
    );

    let backlog = fault.retransmit_backlog(injected.elapsed());
    fault.clear(store)?;
    let restored = Instant::now();
    let mut attempt = 0;
    crate::protocol::retry(
        "the cards after the outage",
        bounds::recovery(store.kind) + backlog,
        || {
            attempt += 1;
            let (_, reply) = event(
                &mut alice,
                &mut home,
                &format!("after-{attempt}"),
                REFRESH,
                None,
            )?;
            ensure!(
                errors(&reply) == 0,
                "{} cards still fail after the outage",
                errors(&reply)
            );
            Ok(())
        },
    )?;
    ensure_alive(cluster)?;
    println!(
        "C4 {label} PASS recovered={}ms",
        restored.elapsed().as_millis()
    );
    Ok(())
}

/// 发一次页面动作并按回执更新 revision；`params` 填进这次调用的实参。
fn event(
    browser: &mut Browser,
    page: &mut Page,
    event_id: &str,
    action: &str,
    params: Option<Value>,
) -> Result<(Duration, Value)> {
    let mut message: Value = serde_json::from_str(&page.event(event_id, &[], Some(action)))?;
    if let Some(params) = params {
        message["calls"][0]["params"] = params;
    }
    let started = Instant::now();
    let response = browser.livecell(&message.to_string())?;
    let elapsed = started.elapsed();
    ensure!(
        response.status == 200,
        "{action} returned {} after {}ms: {}",
        response.status,
        elapsed.as_millis(),
        body(&response)
    );
    let reply = livecell::reply(&response.body, event_id)?;
    ensure!(!livecell::failed(&reply), "{action} failed: {reply}");
    page.revision = reply["revision"].as_u64().unwrap_or(page.revision);
    Ok((elapsed, reply))
}

/// 回执里渲染出的读取失败卡片数：morph 的 HTML 在字符串值里。
fn errors(value: &Value) -> usize {
    match value {
        Value::String(text) => text.matches(ERROR_STATE).count(),
        Value::Array(items) => items.iter().map(errors).sum(),
        Value::Object(fields) => fields.values().map(errors).sum(),
        _ => 0,
    }
}
