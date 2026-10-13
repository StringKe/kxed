//! `LivecellRuntime::publish` 从非 owner 进程到达 owner 上的订阅页：Node A 发布，Node B 的 page 在本机执行 `info` 后重渲染。

use super::spawn::{http_a, BROADCAST_TOKEN};
use super::ws::WsClient;
use crate::protocol::http;
use anyhow::{ensure, Context, Result};

/// `socket` 已连到 Node B 自己持有的 page，它的状态只在 Node B 的内存里：这条连接上出现带公告文本的 morph，
/// 只能是 Node A 发布的消息经 mesh 到达 Node B、在 Node B 上执行 `info` 并渲染的结果。
pub(super) fn assert_cluster_publish(socket: &mut WsClient) -> Result<()> {
    let authorization = format!("Bearer {BROADCAST_TOKEN}");
    let anonymous = http::request_to(
        "127.0.0.1",
        http_a(),
        "127.0.0.1",
        "POST",
        "/cluster-publish",
        None,
    )?;
    ensure!(
        anonymous.status == 401,
        "anonymous cluster-publish returned {}",
        anonymous.status
    );
    let published = http::request_with_headers_to(
        "127.0.0.1",
        http_a(),
        "127.0.0.1",
        "POST",
        "/cluster-publish",
        &[("authorization", authorization.as_str())],
        None,
    )?;
    let body = String::from_utf8_lossy(&published.body);
    ensure!(
        published.status == 200,
        "cluster-publish trigger on node A returned {}: {body}",
        published.status
    );

    let rendered = socket
        .recv_text()
        .context("node B did not re-render after the cross-process publish")?;
    ensure!(
        rendered.contains("\"kind\":\"morph\""),
        "node B frame after publish is not a morph: {rendered}"
    );
    ensure!(
        rendered.contains("Announcement: cluster-publish-smoke"),
        "node B page did not render the published announcement: {rendered}"
    );
    Ok(())
}
