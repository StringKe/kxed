//! 最小 HTTP/1.1 客户端，只取状态码与正文；指标按 Prometheus 文本逐行取值。

use std::net::SocketAddr;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const CONNECT_LIMIT: Duration = Duration::from_millis(500);
const READ_LIMIT: Duration = Duration::from_secs(5);

/// 连接失败、超时与格式错误都返回 `None`，调用方按「不可达」处理。
pub(super) async fn request(addr: SocketAddr, method: &str, path: &str) -> Option<(u16, String)> {
    let mut stream = tokio::time::timeout(CONNECT_LIMIT, TcpStream::connect(addr))
        .await
        .ok()?
        .ok()?;
    let raw = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
    );
    stream.write_all(raw.as_bytes()).await.ok()?;
    let mut buffer = Vec::new();
    tokio::time::timeout(READ_LIMIT, stream.read_to_end(&mut buffer))
        .await
        .ok()?
        .ok()?;
    let text = String::from_utf8_lossy(&buffer).into_owned();
    let (head, body) = text.split_once("\r\n\r\n")?;
    let status = head.split_whitespace().nth(1)?.parse::<u16>().ok()?;
    Some((status, body.to_owned()))
}

pub(super) async fn status(addr: SocketAddr, method: &str, path: &str) -> Option<u16> {
    request(addr, method, path).await.map(|(status, _)| status)
}

/// `name value` 或 `name{labels} value` 形式的单个样本；`labels` 为空时只匹配不带标签的行。
pub(super) fn sample(body: &str, name: &str, labels: &str) -> Option<f64> {
    let key = if labels.is_empty() {
        name.to_owned()
    } else {
        format!("{name}{{{labels}}}")
    };
    body.lines()
        .filter_map(|line| line.strip_prefix(key.as_str()))
        .find_map(|rest| rest.strip_prefix(' ')?.trim().parse::<f64>().ok())
}

/// 一次 `/metrics` 抓取里本场景关心的几项；抓不到或缺项时整体为 `None`。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Gauges {
    pub live_nodes: u64,
    pub sessions: u64,
    pub over_capacity: u64,
    pub degraded_over_limit: u64,
}

pub(super) async fn gauges(ops: SocketAddr) -> Option<Gauges> {
    let (status, body) = request(ops, "GET", "/metrics").await?;
    if status != 200 {
        return None;
    }
    let value = |name: &str, labels: &str| sample(&body, name, labels).map(|number| number as u64);
    Some(Gauges {
        live_nodes: value("kxed_fabric_live_nodes", "")?,
        sessions: value("kxed_fabric_sessions", "")?,
        over_capacity: value("kxed_fabric_over_capacity", "")?,
        degraded_over_limit: value("kxed_placement_degraded_reason", "reason=\"over_limit\"")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODY: &str = "# TYPE kxed_fabric_sessions gauge\nkxed_fabric_sessions 31\nkxed_fabric_sessions_total 7\nkxed_placement_degraded_reason{reason=\"over_limit\"} 1\nkxed_placement_degraded_reason{reason=\"quorum\"} 0\n";

    #[test]
    fn samples_match_the_exact_name_and_label_set() {
        assert_eq!(sample(BODY, "kxed_fabric_sessions", ""), Some(31.0));
        assert_eq!(
            sample(
                BODY,
                "kxed_placement_degraded_reason",
                "reason=\"over_limit\""
            ),
            Some(1.0)
        );
        assert_eq!(
            sample(BODY, "kxed_placement_degraded_reason", "reason=\"quorum\""),
            Some(0.0)
        );
        assert_eq!(sample(BODY, "kxed_fabric_missing", ""), None);
    }
}
