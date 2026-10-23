//! 跨进程撤销把页面踢出：carol 的 page 与 WebSocket 都在节点 B，同一 session 在节点 A 登出，
//! 节点 B 上这条连接的下一条命令收到 `unauthorized` 回执，随后连接关闭。

use super::browser::Browser;
use super::livecell::{self, Socket};
use super::recovery::saved;
use super::spawn::Cluster;
use anyhow::{ensure, Context, Result};

pub fn sign_out_elsewhere(cluster: &Cluster, password: &str, label: &str) -> Result<()> {
    let (holder, other) = (cluster.nodes[1].http, cluster.nodes[2].http);
    let mut carol = Browser::new(holder);
    carol.sign_in("carol", password, None, "globex")?;
    let (page, _) = livecell::mount(&mut carol, "/t/globex/orders/create")?;
    let (mut socket, _) = Socket::open(&carol, &page)?;
    let typing = |event_id: &str| page.event(event_id, &[("title", "Before sign-out")], None);
    saved(
        &socket.send(&typing("c3-signed-in"), "c3-signed-in")?,
        "field update before sign-out",
    )?;
    carol.port = other;
    let signed_out = carol.submit("/account/logout", "/account/logout", &[])?;
    ensure!(
        signed_out.status == 303,
        "logout on node 2 returned {}",
        signed_out.status
    );
    let reply = socket
        .send(&typing("c3-signed-out"), "c3-signed-out")
        .context("the revoked page answered nothing before closing")?;
    ensure!(
        reply["error"]["code"] == "unauthorized",
        "the page on node 1 accepted a command after logout on node 2: {reply}"
    );
    socket
        .await_end()
        .context("the revoked page kept its WebSocket open")?;
    println!(
        "{label} logout on node 2 -> page on node 1 got unauthorized and its WebSocket closed"
    );
    Ok(())
}
