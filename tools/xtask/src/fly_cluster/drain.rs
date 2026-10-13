//! owner 正常停机：page 归节点 1、WebSocket 经节点 2 代理，SIGTERM 节点 1 后进程以 0 退出，
//! 同一条代理连接收到 remount 信号而不是断线，重挂到存活节点后保存只落一行。

use super::livecell::{self, has_remount, remount_reason, Page, Socket};
use super::recovery::{remount, save_twice_over_http, saved, REMOUNT_WINDOW};
use super::spawn::Cluster;
use super::tenant::{order_fields, Accounts};
use anyhow::{bail, ensure, Context, Result};
use std::time::{Duration, Instant};

/// recovery 开启时代理帧在 owner drain 期间与退出后都得到 remount 信号；连接被关掉就是违反合同，不回落 POST。
fn await_remount_over_socket(socket: &mut Socket, page: &Page) -> Result<String> {
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut attempt = 0;
    let mut last = String::from("no reply");
    while Instant::now() < deadline {
        attempt += 1;
        let event_id = format!("drain-{attempt}");
        let reply = socket
            .send(
                &page.event(&event_id, &[("title", "probe")], None),
                &event_id,
            )
            .context("the proxied WebSocket closed instead of carrying a remount signal")?;
        if has_remount(&reply) {
            return Ok(remount_reason(&reply).unwrap_or("none").to_owned());
        }
        last = reply.to_string();
        std::thread::sleep(Duration::from_millis(200));
    }
    bail!(
        "no remount signal on the proxied WebSocket for page {} within 20s, last: {last}",
        page.token
    )
}

pub fn sigterm_owner(cluster: &mut Cluster, accounts: &mut Accounts, label: &str) -> Result<()> {
    let reference = "C3-DRAINED";
    let fields = order_fields(reference, "Owner drained");
    accounts.bob.port = cluster.nodes[1].http;
    let (page, _) = livecell::mount(&mut accounts.bob, "/t/acme/orders/create")?;
    accounts.bob.port = cluster.nodes[2].http;
    let (mut socket, _) = Socket::open(&accounts.bob, &page)?;
    let typed = socket.send(
        &page.event("c3-drain-typing", &fields, None),
        "c3-drain-typing",
    )?;
    saved(&typed, "proxied field update before drain")?;
    let started = Instant::now();
    cluster.terminate(1)?;
    let drained = started.elapsed().as_millis();
    let reason = await_remount_over_socket(&mut socket, &page)?;
    ensure!(
        matches!(reason.as_str(), "gone" | "unavailable"),
        "remount signal carried reason {reason}"
    );
    let next = remount(&mut accounts.bob, &page, &fields, reference, REMOUNT_WINDOW)?;
    ensure!(
        next.tag() != page.tag(),
        "remounted page still carries the drained owner tag"
    );
    save_twice_over_http(&mut accounts.bob, &next, &fields, reference)?;
    accounts.acme.push(reference.to_owned());
    cluster.relaunch(1)?;
    super::wait_ready(cluster, 3)?;
    accounts.bob.port = cluster.nodes[1].http;
    println!(
        "{label} PASS sigterm node=1 exit=0 after {drained}ms proxied-websocket remount reason={reason} remount tag={} {reference} rows=1",
        next.tag()
    );
    Ok(())
}
