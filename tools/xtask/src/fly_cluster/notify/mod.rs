mod build;
pub(crate) mod probe;

use super::browser::Browser;
use super::livecell::{self, Socket};
use super::partition::{NETFILTER_VARIABLE, docker::Placement};
use crate::protocol;
use crate::support::evidence::Evidence;
use anyhow::{Context, Result, bail, ensure};
use probe::{Node, SEND_BOUND, cross_version_drop, live_nodes, relay, send};
use std::process::{Command, Stdio};
use std::time::Duration;

const STARTUP: Duration = Duration::from_secs(120);
const CONVERGENCE: Duration = Duration::from_secs(60);
const CREDIT_ATTEMPTS: usize = 2 * 256;

/// reliability 的入口：缺 docker 守护进程、变量或 netfilter 镜像时记 UNKNOWN，不记 PASS。
pub(super) fn evidence() -> Result<Evidence> {
    let netfilter = std::env::var(NETFILTER_VARIABLE)
        .ok()
        .filter(|image| !image.trim().is_empty());
    let Some(netfilter) = netfilter else {
        return Ok(Evidence::Unknown(format!(
            "notify-relay needs {NETFILTER_VARIABLE}"
        )));
    };
    if !docker(&["info"]) {
        return Ok(Evidence::Unknown(
            "notify-relay needs a running docker daemon".to_owned(),
        ));
    }
    if !docker(&["image", "inspect", &netfilter]) {
        return Ok(Evidence::Unknown(format!(
            "notify-relay needs {netfilter} (docker compose --profile tools build netfilter)"
        )));
    }
    run()?;
    Ok(Evidence::Pass)
}

fn docker(args: &[&str]) -> bool {
    Command::new("docker")
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

pub(super) fn run() -> Result<()> {
    let netfilter = std::env::var(NETFILTER_VARIABLE).context(NETFILTER_VARIABLE)?;
    crate::support::require_images(&[(
        &netfilter,
        "docker compose --profile tools build netfilter",
    )])?;
    let image = build::images()?;
    let result = execute(&image, &netfilter);
    let cleanup = build::cleanup(&image);
    result?;
    cleanup
}

fn execute(image: &str, netfilter: &str) -> Result<()> {
    let password = crate::support::random_hex(18)?;
    let env: Vec<(String, String)> = [
        ("KXED__FLY_TENANT__SEED_PASSWORD", password.clone()),
        (
            "KXED__FLY__ACCOUNTS__TOTP_KEY",
            crate::support::random_hex(32)?,
        ),
        ("KXED__FABRIC__PSK", crate::support::random_hex(32)?),
        ("KXED__FABRIC__ALLOW_PROCESS_LOCAL", "rate_limit".to_owned()),
        ("KXED__FABRIC__PLACEMENT__QUORUM", "2".to_owned()),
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
        .and_then(|()| {
            (0..3).try_for_each(|index| placement.launch_binary(index, &env, build::CURRENT))
        })
        .and_then(|()| partition(&placement, &password))
        .and_then(|()| mixed(&placement, &env, &password))
        .and_then(|()| placement.stop_all());
    if result.is_err() {
        placement.print_logs();
    }
    result
}

fn node(placement: &Placement, index: usize) -> Node {
    Node {
        http: placement.nodes[index].http,
        management: placement.nodes[index].management,
    }
}

fn management(placement: &Placement, index: usize) -> u16 {
    placement.nodes[index].management
}

fn partition(placement: &Placement, password: &str) -> Result<()> {
    ready(placement, STARTUP)?;
    let mut owner = Browser::new(placement.nodes[0].http);
    owner.sign_in("alice", password, None, "acme")?;
    let (page, _) = livecell::mount(&mut owner, "/t/acme/orders")?;
    let (mut socket, _) = Socket::open(&owner, &page)?;
    let mut sender = owner.clone();
    sender.port = placement.nodes[1].http;
    send(&mut sender, "notify-before-partition")?;
    socket.await_push("notify-before-partition")?;
    let sender_node = management(placement, 1);
    let rejected = relay(sender_node, "rejected")?;
    let isolated = placement.nodes[0].ip;
    placement.filter(0, &[placement.nodes[1].ip, placement.nodes[2].ip])?;
    placement.filter(1, &[isolated])?;
    placement.filter(2, &[isolated])?;
    let mut worst = Duration::ZERO;
    let mut count = 0;
    // 信用耗尽前失效检测可能先把对端摘出成员表，此后的 relay 停止发送，也就没有 rejected；两种结局的调用都必须有界返回。
    let mut evicted = false;
    for index in 0..CREDIT_ATTEMPTS {
        worst = worst.max(send(&mut sender, &format!("notify-partition-{index}"))?);
        count += 1;
        if relay(sender_node, "rejected")? > rejected {
            break;
        }
        if live_nodes(sender_node)? < 3.0 {
            evicted = true;
            break;
        }
    }
    let increase = relay(sender_node, "rejected")? - rejected;
    ensure!(
        increase > 0.0 || evicted,
        "partition calls={count} without increasing rejected or evicting the peer: live_nodes={}, sent={}, skipped={}",
        live_nodes(sender_node)?,
        relay(sender_node, "sent")?,
        relay(sender_node, "skipped")?
    );
    println!(
        "PASS notify partition: calls={count}, max={}ms, bound={}ms, rejected +{increase}, peer evicted={evicted}",
        worst.as_millis(),
        SEND_BOUND.as_millis()
    );
    for index in 0..3 {
        placement.filter(index, &[])?;
    }
    ready(placement, CONVERGENCE)?;
    // 分区积压的推送不占新通知的观察窗口，另挂一个真实页面。
    let (fresh, _) = livecell::mount(&mut owner, "/t/acme/orders")?;
    let (mut socket, _) = Socket::open(&owner, &fresh)?;
    let recipient = management(placement, 0);
    let delivered = relay(recipient, "delivered")?;
    send(&mut sender, "notify-after-healing")?;
    socket.await_push("notify-after-healing")?;
    protocol::retry("healed recipient delivery counter", CONVERGENCE, || {
        ensure!(relay(recipient, "delivered")? > delivered);
        Ok(())
    })?;
    println!(
        "PASS notify healed: node 1 -> node 0 page received notify-after-healing; delivered increased"
    );
    Ok(())
}

fn mixed(placement: &Placement, env: &[(String, String)], password: &str) -> Result<()> {
    placement.remove_node(0)?;
    placement.launch_binary(0, env, build::OLD)?;
    ready(placement, STARTUP)?;
    // 节点 0 运行 LC_VERSION 减一的基线二进制，节点 1 运行当前二进制；两个方向互相独立，一个失败不遮蔽另一个。
    let (old, current) = (node(placement, 0), node(placement, 1));
    let old_receives = cross_version_drop(old, current, password, "old").map(|elapsed| {
        println!(
            "PASS notify mixed old receiver: the older LC_VERSION dropped the newer frame (sender returned in {}ms), local page active, rejected counter increased, delivered unchanged",
            elapsed.as_millis()
        );
    });
    let head_receives = cross_version_drop(current, old, password, "head").map(|elapsed| {
        println!(
            "PASS notify mixed head receiver: HEAD dropped the older frame (old sender returned in {}ms), local page active, rejected counter increased, delivered unchanged",
            elapsed.as_millis()
        );
    });
    match (old_receives, head_receives) {
        (Err(old), Err(head)) => bail!("{old:#}; {head:#}"),
        (old, head) => old.and(head),
    }
}

fn ready(placement: &Placement, window: Duration) -> Result<()> {
    protocol::retry("notify cluster readiness", window, || {
        for index in 0..3 {
            ensure!(
                live_nodes(management(placement, index))? == 3.0,
                "node {index} has not converged"
            );
        }
        Ok(())
    })
}
