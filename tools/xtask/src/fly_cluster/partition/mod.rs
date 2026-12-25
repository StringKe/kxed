//! C3 分区：只切断 page owner 与其他进程之间的 Fabric（session 与 gossip），HTTP 与共享 SQLite 都不断；判据是经非 owner 的写命令按结果未知或暂时不可用结束、重挂到存活进程后同一 reference 只落一行，owner 一侧仍可保存的分区前 page 也不写第二行，恢复后分区前 page 在 `resume_idle_timeout` 内被回收。

mod command;
pub(super) mod docker;

use super::browser::Browser;
use super::livecell::{self, failed, has_remount, remount_reason};
use super::recovery::{SAVE, await_gone, remount, saved};
use super::tenant::{list, occurrences, order_fields};
use crate::protocol::http::{self, Response};
use crate::support::{self, evidence::Evidence};
use anyhow::{Result, bail, ensure};
use docker::Placement;
use std::time::{Duration, Instant};

/// 提供 `iptables-restore` 的本地镜像；未设置时分区场景不运行，结果记 UNKNOWN。
pub const NETFILTER_VARIABLE: &str = "KXED_FLY_CLUSTER_NETFILTER_IMAGE";
const PATH: &str = "/t/acme/orders/create";
const REFERENCE: &str = "C3-PARTITION";
/// 容器启动加 debug 构建的迁移与放置收敛。
const STARTUP: Duration = Duration::from_secs(120);
/// 被隔离的 owner 要先被 Fabric 判死，再走完 `gone_grace`，存活进程才在本机重挂。
const PARTITION_REMOUNT: Duration = Duration::from_secs(60);
/// `LivecellLimits` 的默认 `resume_idle_timeout` 与 `sweep_interval`，fly-tenant 不改它们；再留一个清扫周期的余量。
const RECLAIM: Duration = Duration::from_secs(300 + 30 + 30);

pub fn evidence() -> Result<Evidence> {
    let netfilter = std::env::var(NETFILTER_VARIABLE)
        .ok()
        .filter(|image| !image.trim().is_empty());
    let Some(netfilter) = netfilter else {
        println!("C3 partition UNKNOWN: {NETFILTER_VARIABLE} is not set");
        return Ok(Evidence::Unknown(format!(
            "partition needs {NETFILTER_VARIABLE}"
        )));
    };
    support::require_images(&[(
        netfilter.as_str(),
        "docker compose --profile tools build netfilter",
    )])?;
    let image = linux_build()?;
    run(&image, &netfilter)?;
    Ok(Evidence::Pass)
}

/// 在 Linux 容器里构建 fly-tenant，返回兼作运行镜像的构建镜像；首次构建可以单独先跑。
pub fn linux_build() -> Result<String> {
    let image = docker::rust_image();
    docker::build_linux(&image)?;
    Ok(image)
}

fn run(image: &str, netfilter: &str) -> Result<()> {
    let password = super::random_hex::<18>()?;
    let env: Vec<(String, String)> = [
        ("KXED__FLY_TENANT__SEED_PASSWORD", password.clone()),
        ("KXED__FLY__ACCOUNTS__TOTP_KEY", super::random_hex::<32>()?),
        ("KXED__FABRIC__PSK", super::random_hex::<32>()?),
        ("KXED__FABRIC__ALLOW_PROCESS_LOCAL", "rate_limit".to_owned()),
        ("KXED__FABRIC__PLACEMENT__QUORUM", "2".to_owned()),
        ("KXED__LIVECELL__FORWARD__GONE_GRACE", "500ms".to_owned()),
        (
            "KXED__DATABASE__URL",
            "sqlite:///data/fly-tenant.sqlite?mode=rwc".to_owned(),
        ),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_owned(), value))
    .collect();
    let placement = Placement::create(image, netfilter, 3)?;
    let result = placement
        .seed(&env)
        .and_then(|()| (0..3).try_for_each(|index| placement.launch(index, &env)))
        .and_then(|()| scenario(&placement, &password))
        .and_then(|()| placement.stop_all());
    if let Err(error) = result {
        placement.print_logs();
        return Err(error);
    }
    println!("PASS: fly-cluster partition");
    Ok(())
}

fn scenario(placement: &Placement, password: &str) -> Result<()> {
    let label = "C3 partition";
    let all = [0, 1, 2];
    wait_ready(placement, &all, 3, STARTUP)?;
    let http = |index: usize| placement.nodes[index].http;
    let fields = order_fields(REFERENCE, "Partitioned owner");
    let mut alice = Browser::new(http(0));
    alice.sign_in("alice", password, None, "acme")?;
    let (mut page, _) = livecell::mount(&mut alice, PATH)?;
    // 分区另一侧的原标签页：保留 page 铸造时的 cookie，重挂换发的 session cookie 只到达存活一侧。
    let mut owner_tab = alice.clone();
    alice.port = http(1);
    let typed = alice.livecell(&page.event("p-typing", &fields, None))?;
    let typed = livecell::reply(&typed.body, "p-typing")?;
    saved(&typed, "field update proxied to the owner")?;
    page.revision = typed["revision"].as_u64().unwrap_or(page.revision);

    let owner = placement.nodes[0].ip;
    let others = [placement.nodes[1].ip, placement.nodes[2].ip];
    placement.filter(0, &others)?;
    placement.filter(1, &[owner])?;
    placement.filter(2, &[owner])?;
    let cut = Instant::now();
    let stale = page.event("p-save", &fields, Some(SAVE));
    let outcome = cut_off(&alice.livecell(&stale)?, "p-save")?;
    let next = remount(&mut alice, &page, &fields, REFERENCE, PARTITION_REMOUNT)?;
    ensure!(
        next.tag() != page.tag(),
        "remount on node 1 kept the partitioned owner tag"
    );
    let remounted = cut.elapsed().as_millis();
    let fresh = next.event("p-save-new", &fields, Some(SAVE));
    let response = alice.livecell(&fresh)?;
    ensure!(
        response.status == 200,
        "save on the remounted page returned {}",
        response.status
    );
    saved(
        &livecell::reply(&response.body, "p-save-new")?,
        "save on the remounted page",
    )?;

    let fork = owner_side(&owner_tab.livecell(&stale)?)?;
    let last_activity = Instant::now();
    rows(&mut alice, "while partitioned")?;

    for index in all {
        placement.filter(index, &[])?;
    }
    wait_ready(placement, &all, 3, STARTUP)?;
    for index in [1, 0] {
        alice.port = http(index);
        rows(&mut alice, &format!("after healing, via node {index}"))?;
    }

    let reclaimed = reclaim(placement, last_activity)?;
    let signal = await_gone(&mut owner_tab, &page, None)?;
    println!(
        "{label} PASS cut-owner node=0 stale-save {outcome}, remount on node 1 after {remounted}ms tag={}, owner-side save {fork}, {REFERENCE} rows=1, old page reclaimed {reclaimed}s after its last command, probe {signal}",
        next.tag()
    );
    Ok(())
}

/// 经非 owner 的写命令在分区下只能是结果未知（409，不带 `Retry-After`）、执行前拒绝（503 带 `Retry-After`）或 remount 信号。
fn cut_off(response: &Response, event_id: &str) -> Result<String> {
    let retry_after = response.headers.contains_key("retry-after");
    let body = String::from_utf8_lossy(&response.body);
    match response.status {
        409 if !retry_after && !body.contains("revision mismatch") => Ok("409".to_owned()),
        503 if retry_after => Ok("503+retry-after".to_owned()),
        200 => {
            let reply = livecell::reply(&response.body, event_id)?;
            ensure!(
                has_remount(&reply),
                "save through a partitioned owner reported success: {reply}"
            );
            Ok(format!(
                "remount reason={}",
                remount_reason(&reply).unwrap_or("none")
            ))
        }
        status => bail!(
            "save through a partitioned owner returned {status} (retry-after={retry_after}): {body}"
        ),
    }
}

/// owner 仍持有分区前 page 与业务库：保存成立时由 reference 幂等拿回已有行，owner 自行拒绝时只能是可重试结论。
fn owner_side(response: &Response) -> Result<String> {
    if response.status == 503 && response.headers.contains_key("retry-after") {
        return Ok("rejected 503+retry-after".to_owned());
    }
    ensure!(
        response.status == 200,
        "owner-side save returned {}: {}",
        response.status,
        String::from_utf8_lossy(&response.body)
    );
    let reply = livecell::reply(&response.body, "p-save")?;
    if has_remount(&reply) {
        return Ok("answered with a remount signal".to_owned());
    }
    ensure!(!failed(&reply), "owner-side save failed: {reply}");
    Ok("accepted on the forked page".to_owned())
}

fn rows(browser: &mut Browser, when: &str) -> Result<()> {
    let count = occurrences(&list(browser, "acme")?, REFERENCE);
    ensure!(count == 1, "{REFERENCE} has {count} rows {when}");
    Ok(())
}

/// 停止向分区前 page 发命令后 lease 停止刷新；node 0 的 page 数归零即分区前 page 已被 sweep 摘除。
fn reclaim(placement: &Placement, last_activity: Instant) -> Result<u64> {
    let management = placement.nodes[0].management;
    while last_activity.elapsed() < RECLAIM {
        let metrics = http::request_to(
            "127.0.0.1",
            management,
            "127.0.0.1",
            "GET",
            "/metrics",
            None,
        )?;
        let text = String::from_utf8(metrics.body)?;
        if gauge(&text, "kxed_livecell_pages") == Some(0.0) {
            return Ok(last_activity.elapsed().as_secs());
        }
        std::thread::sleep(Duration::from_secs(2));
    }
    bail!(
        "node 0 still holds Livecell pages {}s after the old page's last command",
        RECLAIM.as_secs()
    )
}

fn wait_ready(placement: &Placement, nodes: &[usize], live: usize, window: Duration) -> Result<()> {
    crate::protocol::retry("fly-tenant containers readiness", window, || {
        for index in nodes {
            let port = placement.nodes[*index].management;
            let ready = http::request_to("127.0.0.1", port, "127.0.0.1", "GET", "/readyz", None)?;
            ensure!(ready.status == 200, "node {index} is not ready");
            let metrics =
                http::request_to("127.0.0.1", port, "127.0.0.1", "GET", "/metrics", None)?;
            let seen = gauge(&String::from_utf8(metrics.body)?, "kxed_fabric_live_nodes");
            ensure!(
                seen == Some(live as f64),
                "node {index} sees {seen:?} live nodes, want {live}"
            );
        }
        Ok(())
    })
}

fn gauge(text: &str, name: &str) -> Option<f64> {
    text.lines()
        .find_map(|line| line.strip_prefix(name)?.strip_prefix(' '))
        .and_then(|value| value.trim().parse().ok())
}

#[cfg(test)]
mod tests;
