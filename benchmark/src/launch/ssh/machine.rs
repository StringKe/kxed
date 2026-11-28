//! 整机暂停与恢复：实例位 i 所在主机是虚拟机时，`KXED_BENCH_SSH_QMP` 的第 i 个端点是它的 QMP 地址。
//! 这是 hypervisor 层的暂停，guest 内核与全部进程一起冻结，与 SIGSTOP 单个进程不同。

use kxed::serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

const IO_LIMIT: Duration = Duration::from_secs(5);

pub(crate) struct MachineControl {
    endpoints: Vec<SocketAddr>,
}

impl MachineControl {
    pub(super) fn parse(value: &str, hosts: usize) -> Result<Self, String> {
        let endpoints = value
            .split(',')
            .map(|entry| {
                entry
                    .trim()
                    .to_socket_addrs()
                    .map_err(|error| format!("KXED_BENCH_SSH_QMP entry {entry:?}: {error}"))?
                    .next()
                    .ok_or_else(|| format!("KXED_BENCH_SSH_QMP entry {entry:?} has no address"))
            })
            .collect::<Result<Vec<_>, String>>()?;
        if endpoints.len() != hosts {
            return Err(format!(
                "KXED_BENCH_SSH_QMP lists {} endpoints for {hosts} hosts",
                endpoints.len()
            ));
        }
        Ok(Self { endpoints })
    }

    pub(crate) fn stop(&self, index: usize) -> Result<(), String> {
        self.command(index, "stop")
    }

    pub(crate) fn cont(&self, index: usize) -> Result<(), String> {
        self.command(index, "cont")
    }

    /// QMP 一次只服务一个连接：每条命令独立建连并在应答后立即关闭。
    fn command(&self, index: usize, name: &str) -> Result<(), String> {
        let endpoint = self
            .endpoints
            .get(index)
            .ok_or_else(|| format!("instance {index} has no QMP endpoint"))?;
        let text = |error: std::io::Error| format!("qmp {endpoint}: {error}");
        let stream = TcpStream::connect_timeout(endpoint, IO_LIMIT).map_err(text)?;
        stream.set_read_timeout(Some(IO_LIMIT)).map_err(text)?;
        stream.set_write_timeout(Some(IO_LIMIT)).map_err(text)?;
        let mut reader = BufReader::new(stream.try_clone().map_err(text)?);
        let mut writer = stream;
        let mut greeting = String::new();
        reader.read_line(&mut greeting).map_err(text)?;
        for execute in ["qmp_capabilities", name] {
            writeln!(writer, "{}", json!({ "execute": execute })).map_err(text)?;
            wait_return(&mut reader, execute, endpoint)?;
        }
        Ok(())
    }
}

/// STOP、RESUME 等异步事件会插在应答之间，只认带 `return` 或 `error` 的行。
fn wait_return(
    reader: &mut impl BufRead,
    command: &str,
    endpoint: &SocketAddr,
) -> Result<(), String> {
    loop {
        let mut line = String::new();
        if reader
            .read_line(&mut line)
            .map_err(|error| format!("qmp {endpoint} {command}: {error}"))?
            == 0
        {
            return Err(format!("qmp {endpoint} closed during {command}"));
        }
        let value: Value = kxed::serde_json::from_str(&line)
            .map_err(|error| format!("qmp {endpoint} {command}: {error}"))?;
        if let Some(error) = value.get("error") {
            return Err(format!("qmp {endpoint} {command} failed: {error}"));
        }
        if value.get("return").is_some() {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_endpoint_is_required_per_host() {
        let control = MachineControl::parse("127.0.0.1:4401, 127.0.0.1:4402", 2).unwrap();
        assert_eq!(control.endpoints[1].port(), 4402);
        assert!(MachineControl::parse("127.0.0.1:4401", 2).is_err());
        assert!(MachineControl::parse("not-an-endpoint", 1).is_err());
    }

    #[test]
    fn events_between_replies_are_skipped() {
        let endpoint: SocketAddr = "127.0.0.1:1".parse().unwrap();
        let mut ok: &[u8] = b"{\"event\":\"STOP\"}\n{\"return\":{}}\n";
        assert!(wait_return(&mut ok, "stop", &endpoint).is_ok());
        let mut bad: &[u8] = b"{\"error\":{\"desc\":\"no\"}}\n";
        assert!(wait_return(&mut bad, "stop", &endpoint).is_err());
    }
}
