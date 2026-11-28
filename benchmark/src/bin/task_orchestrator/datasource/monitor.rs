//! Redis/Valkey 的 `MONITOR` 按服务器收到命令的时刻逐条记录，迟到送达的结算只有在服务器侧才看得到。
//! 控制进程不经被切断的网络命名空间，独立连接数据源；docker 放置的服务器与各实例共用一个内核时钟。

use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::task::JoinHandle;

/// 一条服务器收到的命令：时刻、客户端地址与原始参数文本。
#[derive(Clone, Debug)]
pub struct Received {
    pub at_micros: u64,
    pub client: IpAddr,
    pub line: String,
}

pub struct Monitor {
    received: Arc<Mutex<Vec<Received>>>,
    reader: JoinHandle<()>,
}

impl Monitor {
    /// SQL 后端返回 `None`；URL 里的密码按原样发送 `AUTH`，不做百分号解码。
    pub async fn start(url: &str, endpoint: SocketAddr) -> Result<Option<Self>, String> {
        let Some((_, rest)) = url
            .split_once("://")
            .filter(|(scheme, _)| matches!(*scheme, "redis" | "valkey"))
        else {
            return Ok(None);
        };
        let authority = rest.split(['/', '?']).next().unwrap_or_default();
        let credentials = authority.rsplit_once('@').map(|(userinfo, _)| userinfo);
        let stream = TcpStream::connect(endpoint)
            .await
            .map_err(|error| format!("MONITOR connect: {error}"))?;
        let (reader, mut writer) = stream.into_split();
        let mut lines = BufReader::new(reader).lines();
        if let Some(userinfo) = credentials {
            let parts: Vec<&str> = match userinfo.split_once(':') {
                Some(("", password)) => vec!["AUTH", password],
                Some((user, password)) => vec!["AUTH", user, password],
                None => vec!["AUTH", userinfo],
            };
            command(&mut writer, &parts).await?;
            expect_ok(&mut lines, "AUTH").await?;
        }
        command(&mut writer, &["MONITOR"]).await?;
        expect_ok(&mut lines, "MONITOR").await?;
        let received = Arc::new(Mutex::new(Vec::new()));
        let sink = received.clone();
        let reader = tokio::spawn(async move {
            // 写半边关闭会让服务器断开 MONITOR 连接，随读循环一起持有到结束。
            let _writer = writer;
            while let Ok(Some(line)) = lines.next_line().await {
                if let Some(entry) = parse(&line) {
                    sink.lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push(entry);
                }
            }
        });
        Ok(Some(Self { received, reader }))
    }

    /// `client` 在 `after_micros` 之后送达、参数里带 `operation` 与任一 TaskId 的命令。
    /// 任一客户端发出的、参数里带 `operation` 与任一 TaskId 的命令，按服务器收到的先后排列。
    pub fn commands(&self, operation: &str, ids: &[String]) -> Vec<Received> {
        let operation = format!("\"{operation}\"");
        self.received
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|entry| {
                entry.line.contains(&operation)
                    && ids.iter().any(|id| entry.line.contains(id.as_str()))
            })
            .cloned()
            .collect()
    }
}

/// 脚本参数里的租约四元组；任何一项不同就是另一次领取。
#[derive(Debug, PartialEq, Eq)]
pub struct Lease {
    pub id: String,
    pub incarnation: String,
    pub owner: String,
    pub generation: String,
}

impl Received {
    /// `MONITOR` 把 JSON 参数里的引号转义成 `\"`，租约是 `\"lease\":{..}` 这一段。
    pub fn lease(&self) -> Option<Lease> {
        let start = self.line.find(r#"\"lease\":{"#)?;
        let body = &self.line[start..];
        let body = &body[..body.find('}')?];
        let field = |key: &str| {
            let marker = format!(r#"\"{key}\":\""#);
            let rest = &body[body.find(&marker)? + marker.len()..];
            Some(rest[..rest.find('\\')?].to_owned())
        };
        Some(Lease {
            id: field("id")?,
            incarnation: field("incarnation")?,
            owner: field("owner")?,
            generation: field("generation")?,
        })
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

async fn command(writer: &mut (impl AsyncWriteExt + Unpin), parts: &[&str]) -> Result<(), String> {
    let mut frame = format!("*{}\r\n", parts.len());
    for part in parts {
        frame.push_str(&format!("${}\r\n{part}\r\n", part.len()));
    }
    writer
        .write_all(frame.as_bytes())
        .await
        .map_err(|error| format!("MONITOR write: {error}"))
}

async fn expect_ok<R: tokio::io::AsyncBufRead + Unpin>(
    lines: &mut tokio::io::Lines<R>,
    what: &str,
) -> Result<(), String> {
    match lines.next_line().await {
        Ok(Some(line)) if line == "+OK" => Ok(()),
        Ok(Some(line)) if line.starts_with('-') => {
            Err(format!("{what} rejected by the datasource"))
        }
        Ok(other) => Err(format!("{what}: unexpected reply {other:?}")),
        Err(error) => Err(format!("{what}: {error}")),
    }
}

/// `+1729600000.123456 [0 172.29.77.3:45678] "EVALSHA" ...`；Lua 内部命令（`[0 lua]`）与无法解析的行跳过。
fn parse(line: &str) -> Option<Received> {
    let rest = line.strip_prefix('+')?;
    let (stamp, rest) = rest.split_once(' ')?;
    let (seconds, fraction) = stamp.split_once('.')?;
    let micros = format!("{fraction:0<6}").get(..6)?.parse::<u64>().ok()?;
    let seconds = seconds.parse::<u64>().ok()?;
    let at_micros = seconds.checked_mul(1_000_000)?.checked_add(micros)?;
    let (client, arguments) = rest.strip_prefix('[')?.split_once("] ")?;
    let address = client.split_once(' ')?.1;
    let client = address.parse::<SocketAddr>().ok()?.ip();
    Some(Received {
        at_micros,
        client,
        line: arguments.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn monitor_lines_keep_server_time_client_and_arguments() {
        let entry = parse(r#"+1729600000.12345 [0 172.29.77.3:45678] "EVALSHA" "abc" "1" "base" "finish" "{\"lease\":{\"id\":\"t1\"}}""#).unwrap();
        assert_eq!(entry.at_micros, 1_729_600_000_123_450);
        assert_eq!(entry.client.to_string(), "172.29.77.3");
        assert!(entry.line.starts_with("\"EVALSHA\""));
        assert!(entry.line.contains("\"finish\""));
        assert!(parse(r#"+1729600000.123456 [0 lua] "RPUSH" "k""#).is_none());
        assert!(parse("+OK").is_none());
    }

    #[test]
    fn rejects_monitor_timestamps_that_overflow_microseconds() {
        assert!(parse("+18446744073709551615.999999 [0 172.29.77.3:45678] \"EVALSHA\"").is_none());
    }

    #[test]
    fn the_lease_comes_from_the_escaped_json_argument() {
        let entry = parse(r#"+1729600000.5 [0 172.29.77.12:4000] "EVALSHA" "d5" "1" "kxed:task:{ns}" "finish" "{\"followers\":[],\"lease\":{\"generation\":\"1\",\"id\":\"e89\",\"incarnation\":\"eb98\",\"owner\":\"49c2\"},\"nonce\":\"eb4a\",\"state\":6}" "\xcb""#).unwrap();
        let lease = entry.lease().unwrap();
        assert_eq!(
            (
                lease.id.as_str(),
                lease.incarnation.as_str(),
                lease.owner.as_str(),
                lease.generation.as_str()
            ),
            ("e89", "eb98", "49c2", "1")
        );
        assert!(
            parse(r#"+1.0 [0 1.2.3.4:5] "EVALSHA" "finish" "{\"state\":6}""#)
                .unwrap()
                .lease()
                .is_none()
        );
    }
}
