use super::load::is_no_route;
use crate::protocol::ws_client::WsClient;
use crate::rooms_cluster::client::{series, Client};
use crate::rooms_cluster::spawn::Cluster;
use crate::support::jwt::Signer;
use anyhow::{bail, ensure, Context, Result};
use std::io::{Read, Write};
use std::net::{TcpStream, UdpSocket};
use std::time::{Duration, Instant};

fn push_subject(index: usize) -> String {
    (2001 + index).to_string()
}

/// full-backend 把 WebSocket 绑到 `<guard>:<subject>`，用户 JWT 落在缺省 guard `user`；返回的是 URL 路径段写法。
pub fn push_uid(index: usize) -> String {
    format!("user%3A{}", push_subject(index))
}

/// 每个存活进程上建一条 WebSocket，经另一个进程 push 到它的 uid：验证成员变化后 presence 路由重新可达。
pub fn websocket_push(
    client: &Client,
    signer: &Signer,
    cluster: &Cluster,
    round: &str,
) -> Result<()> {
    let ports: Vec<(usize, u16)> = cluster
        .nodes
        .iter()
        .filter(|node| node.serving())
        .map(|node| (node.index, node.http))
        .collect();
    for (turn, (index, port)) in ports.iter().enumerate() {
        let uid = push_uid(*index);
        let mut socket = WsClient::connect_with_bearer(
            "127.0.0.1",
            *port,
            "127.0.0.1",
            "/ws",
            Some(&signer.user(&push_subject(*index))?),
            Duration::from_secs(3),
        )
        .with_context(|| format!("node {index} WebSocket"))?;
        ensure!(
            socket.recv()?.bytes() == b"bound to uid and joined lobby",
            "node {index} WebSocket bind"
        );
        let via = ports[(turn + 1) % ports.len()].1;
        deliver(
            client,
            &mut socket,
            via,
            &uid,
            &format!("probe-{round}-{index}"),
        )
        .with_context(|| format!("push to node {index}"))?;
        let _ = socket.close_normally();
    }
    Ok(())
}

/// 经 `via` 反复 push 到 `uid`，直到 `socket` 读到这条 push；读窗口里 tungstenite 顺带回 Pong，连接不会因读空闲被关。
pub fn deliver(
    client: &Client,
    socket: &mut WsClient,
    via: u16,
    uid: &str,
    text: &str,
) -> Result<()> {
    socket.set_read_timeout(Duration::from_millis(500))?;
    let body = format!(r#"{{"text":"{text}"}}"#);
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        ensure!(
            Instant::now() < deadline,
            "push via {via} was not delivered within 30s"
        );
        let response =
            client.request(via, "POST", &format!("/push/{uid}"), Some(body.as_bytes()))?;
        // 新绑定的 uid 经 presence 同步传到转发进程之前，`ctx.push` 返回 `Ok(false)`，full-backend 的 `/push/{uid}` 回 no_route 的 404，在期限内重试。
        ensure!(
            matches!(response.status, 200 | 503)
                || (response.status == 404 && is_no_route(&response.body)),
            "push via {via} returned {}: {}",
            response.status,
            String::from_utf8_lossy(&response.body)
        );
        let window = Instant::now() + Duration::from_secs(1);
        while Instant::now() < window {
            let Ok(frame) = socket.recv() else { break };
            let event: serde_json::Value =
                serde_json::from_slice(frame.bytes()).unwrap_or_default();
            if event["body"]["message_type"] == "http.push" && event["body"]["text"] == text {
                return Ok(());
            }
        }
    }
}

pub fn tcp_and_udp_echo(cluster: &Cluster) -> Result<()> {
    for node in cluster.nodes.iter().filter(|node| node.serving()) {
        let mut stream = TcpStream::connect(("127.0.0.1", node.tcp))
            .with_context(|| format!("node {} TCP", node.index))?;
        stream.set_read_timeout(Some(Duration::from_secs(3)))?;
        for payload in [b"mixed-user".as_slice(), b"mixed-payload".as_slice()] {
            stream.write_all(&(payload.len() as u32).to_le_bytes())?;
            stream.write_all(payload)?;
        }
        let echo = read_echo(&mut stream)?;
        ensure!(
            echo == b"mixed-payload",
            "node {} TCP echo mismatch",
            node.index
        );

        let socket = UdpSocket::bind("127.0.0.1:0")?;
        socket.connect(("127.0.0.1", node.udp))?;
        socket.set_read_timeout(Some(Duration::from_millis(500)))?;
        let mut buffer = [0_u8; 256];
        let echoed = (0..20).any(|_| {
            socket.send(b"mixed-udp").is_ok()
                && socket
                    .recv(&mut buffer)
                    .is_ok_and(|length| &buffer[..length] == b"mixed-udp")
        });
        ensure!(echoed, "node {} UDP echo not received", node.index);
    }
    Ok(())
}

fn read_echo(reader: &mut impl Read) -> Result<Vec<u8>> {
    let mut length = [0_u8; 4];
    reader.read_exact(&mut length)?;
    let length = u32::from_le_bytes(length) as usize;
    ensure!(
        length <= b"mixed-payload".len(),
        "TCP echo exceeded probe payload length"
    );
    let mut echo = vec![0; length];
    reader.read_exact(&mut echo)?;
    Ok(echo)
}

/// 每秒一次的 Cron 在全集群只由一个进程触发：6s 内至少 3 次，至多 8 次。
pub fn cron_ticks(client: &Client, cluster: &Cluster) -> Result<u64> {
    let before = cron_total(client, cluster)?;
    std::thread::sleep(Duration::from_secs(6));
    let ticks = cron_total(client, cluster)? - before;
    ensure!(
        (3..=8).contains(&ticks),
        "Cron fired {ticks} times in 6s across the cluster"
    );
    Ok(ticks)
}

fn cron_total(client: &Client, cluster: &Cluster) -> Result<u64> {
    const TICKS: &str = "full_backend_cron_ticks_total";
    let mut total = 0.0;
    for node in cluster.nodes.iter().filter(|node| node.serving()) {
        let text = client.metrics(node.http)?;
        // 应用的 counter 在该进程首次加一之前没有序列，按 0 计。
        if text
            .lines()
            .any(|line| line.starts_with(&format!("{TICKS} ")))
        {
            total += series(&text, TICKS)?;
        }
    }
    Ok(total as u64)
}

pub fn schedule_cron(client: &Client, cluster: &Cluster) -> Result<()> {
    let port = cluster.nodes[0].http;
    crate::protocol::retry("Cron schedule", Duration::from_secs(30), || {
        let response = client.request(port, "POST", "/cron/tick", None)?;
        ensure!(
            response.status == 200,
            "cron schedule returned {}",
            response.status
        );
        Ok(())
    })
}

/// 接纳过的持久 Task 必须在共享库里终止于 succeeded；lost、failed 等终态或超时都判失败。
pub fn tasks_succeeded(client: &Client, cluster: &Cluster, ids: &[String]) -> Result<()> {
    let ports: Vec<u16> = cluster
        .nodes
        .iter()
        .filter(|node| node.serving())
        .map(|node| node.http)
        .collect();
    let deadline = Instant::now() + Duration::from_secs(60);
    for (turn, id) in ids.iter().enumerate() {
        let mut attempt = turn;
        loop {
            let port = ports[attempt % ports.len()];
            if let Ok(response) = client.request(port, "GET", &format!("/tasks/{id}"), None) {
                let status: serde_json::Value =
                    serde_json::from_slice(&response.body).unwrap_or_default();
                match (response.status, status["status"].as_str()) {
                    (200, Some("succeeded")) => break,
                    (200, Some("scheduled" | "queued" | "running")) | (503, _) => {}
                    (code, state) => bail!("task {id} on {port}: HTTP {code} status {state:?}"),
                }
            }
            ensure!(
                Instant::now() < deadline,
                "task {id} did not succeed within 60s"
            );
            attempt += 1;
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    Ok(())
}

pub fn no_panics(cluster: &Cluster) -> Result<()> {
    for log in cluster.logs() {
        let text = std::fs::read_to_string(&log)?;
        ensure!(
            !text.contains("panicked"),
            "{} contains a panic",
            log.display()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::read_echo;
    use std::io::Cursor;

    #[test]
    fn tcp_echo_rejects_oversized_length_before_reading_body() {
        for length in [b"mixed-payload".len() as u32 + 1, u32::MAX] {
            let mut input = Cursor::new(length.to_le_bytes());
            let error = read_echo(&mut input).unwrap_err();
            assert!(error.to_string().contains("exceeded probe payload length"));
            assert_eq!(input.position(), 4);
        }
    }

    #[test]
    fn tcp_echo_reads_probe_payload_and_rejects_truncated_body() {
        let payload = b"mixed-payload";
        let mut input = (payload.len() as u32).to_le_bytes().to_vec();
        input.extend_from_slice(payload);
        assert_eq!(read_echo(&mut input.as_slice()).unwrap(), payload);
        input.pop();
        assert!(read_echo(&mut input.as_slice()).is_err());
    }
}
